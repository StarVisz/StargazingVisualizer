import { describe, expect, it } from "vitest";
import type { ImageRole, Project, SkyObject } from "../types";
import {
  imageDay,
  isPosterImage,
  arrange,
  DEFAULT_TITLE,
  emptySettings,
  moveTile,
  posterObjects,
  posterYears,
  readSettings,
  type PosterObject,
  type PosterSettings,
} from "./auswahl";

const skyObject = (id: string): SkyObject => ({
  id,
  code: id,
  name: id,
  kind: "Nebel",
  kindLabel: "Nebel",
  constellation: "Cep",
  ra: 344,
  dec: 62,
  magnitude: 7,
  sizeArcmin: [50, 30],
  distanceLy: 2400,
  aliases: [],
});

const project = (
  id: number,
  overrides: Partial<Project> & { mainRole?: ImageRole | null; modifiedMs?: number; exposureS?: number } = {},
): Project => {
  const { mainRole, modifiedMs = 0, exposureS = 0, ...rest } = overrides;
  const mainImage =
    mainRole === undefined || mainRole === null
      ? null
      : { id: id * 10, role: mainRole, width: 2000, height: 2500, modifiedMs };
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
    exposure: { seconds: exposureS, count: exposureS > 0 ? Math.round(exposureS / 10) : 0, byFilter: [] },
    nights: rest.firstNight || rest.lastNight ? 1 : 0,
    firstNight: null,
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

describe("posterYears und posterObjects", () => {
  it("fasst drei Ordner eines Objekts zusammen, auch wenn nur der Ordner ohne Aufnahmen ein fertiges Bild hat (Höhlennebel)", () => {
    const cave = skyObject("Sh2-155");
    const rawLp = project(1, {
      name: "Hoehlennebel_LP",
      object: cave,
      mainRole: "stack",
      exposureS: 10800,
      firstNight: "2026-08-10",
      lastNight: "2026-09-01",
    });
    const rawIr = project(2, {
      name: "Hoehlennebel_IRCUT",
      object: cave,
      mainRole: "final",
      modifiedMs: 1000,
      exposureS: 3600,
      firstNight: "2026-09-20",
      lastNight: "2026-10-05",
    });
    const combined = project(3, {
      name: "Hoehlennebel_Kombi",
      object: cave,
      mainRole: "final",
      modifiedMs: 5000,
      exposureS: 0,
      firstNight: null,
      lastNight: null,
    });

    const firstNights2026 = new Map<number, string>([
      [1, "2026-08-10"],
      [2, "2026-09-20"],
    ]);
    // Bilddatum 2027 darf kein eigenes Jahr erzeugen, weil andere Ordner der Gruppe Aufnahmen haben.
    const imageDates = new Map<number, string>([[3, "2027-01-05"]]);

    expect(posterYears([rawLp, rawIr, combined], imageDates)).toEqual([2026]);

    const objects2026 = posterObjects([rawLp, rawIr, combined], 2026, firstNights2026, imageDates, {});
    expect(objects2026).toHaveLength(1);
    const entry = objects2026[0];
    expect(entry).toBeDefined();
    if (entry) {
      expect(entry.key).toBe("object:Sh2-155");
      expect(entry.project.id).toBe(2); // längere Belichtung als Kombi (3600 vs 0)
      expect(entry.choices.map((c) => c.id)).toEqual([2, 3]);
      expect(entry.members).toEqual([1, 2, 3]);
      expect(entry.date).toBe("2026-08-10");
    }

    // picks sticht ohne Beachtung von Groß-/Kleinschreibung.
    const picked = posterObjects(
      [rawLp, rawIr, combined],
      2026,
      firstNights2026,
      imageDates,
      { "object:Sh2-155": "hoehlennebel_kombi" },
    );
    expect(picked[0]?.project.id).toBe(3);
    expect(picked[0]?.choices.map((c) => c.id)).toEqual([2, 3]);

    // In 2027 gibt es keine Aufnahmen der Gruppe → nicht dabei.
    expect(posterObjects([rawLp, rawIr, combined], 2027, new Map(), imageDates, {})).toEqual([]);

    // Auch wenn nur der Ordner ohne Aufnahmen ein fertiges Bild trägt, zählt das Objekt über die Aufnahmen der Gruppe.
    const rawIrStackOnly = project(2, {
      name: "Hoehlennebel_IRCUT",
      object: cave,
      mainRole: "masterstack",
      exposureS: 3600,
      firstNight: "2026-09-20",
      lastNight: "2026-10-05",
    });
    const onlyCombinedFinal = posterObjects([rawLp, rawIrStackOnly, combined], 2026, firstNights2026, imageDates, {});
    expect(onlyCombinedFinal).toHaveLength(1);
    expect(onlyCombinedFinal[0]?.project.id).toBe(3);
    expect(onlyCombinedFinal[0]?.members).toEqual([1, 2, 3]);
    expect(onlyCombinedFinal[0]?.date).toBe("2026-08-10");
  });

  it("sortiert choices nach Belichtung, dann Änderungszeit, dann Name", () => {
    const obj = skyObject("NGC7000");
    const p1 = project(1, { name: "Beta", object: obj, mainRole: "final", exposureS: 1800, modifiedMs: 500, firstNight: "2026-05-01" });
    const p2 = project(2, { name: "Alpha", object: obj, mainRole: "final", exposureS: 1800, modifiedMs: 500, firstNight: "2026-05-02" });
    const p3 = project(3, { name: "Gamma", object: obj, mainRole: "final", exposureS: 1800, modifiedMs: 900, firstNight: "2026-05-03" });
    const p4 = project(4, { name: "Delta", object: obj, mainRole: "final", exposureS: 3600, modifiedMs: 100, firstNight: "2026-05-04" });
    const firstNights = new Map<number, string>([[1, "2026-05-01"]]);

    const res = posterObjects([p1, p2, p3, p4], 2026, firstNights, new Map(), {});
    expect(res[0]?.choices.map((c) => c.name)).toEqual(["Delta", "Gamma", "Alpha", "Beta"]);
  });

  it("ordnet ein Objekt mit Aufnahmen in 2026 und 2027 beiden Jahren zu, nicht aber anderen Jahren", () => {
    const m31 = project(10, {
      name: "Andromeda",
      object: skyObject("M31"),
      mainRole: "final",
      exposureS: 7200,
      firstNight: "2026-12-20",
      lastNight: "2027-01-10",
    });
    const imageDates = new Map<number, string>([[10, "2025-12-01"]]);

    expect(posterYears([m31], imageDates)).toEqual([2027, 2026]);

    const in2026 = posterObjects([m31], 2026, new Map([[10, "2026-12-20"]]), imageDates, {});
    const in2027 = posterObjects([m31], 2027, new Map([[10, "2027-01-10"]]), imageDates, {});
    const in2025 = posterObjects([m31], 2025, new Map(), imageDates, {});

    expect(in2026.map((o) => [o.key, o.date])).toEqual([["object:M31", "2026-12-20"]]);
    expect(in2027.map((o) => [o.key, o.date])).toEqual([["object:M31", "2027-01-10"]]);
    expect(in2025).toEqual([]);
  });

  it("hält Sonnensystem ohne Aufnahmen getrennt und nutzt das Bilddatum", () => {
    const moonObj = skyObject("Moon");
    const fullMoon = project(20, {
      name: "Mond_Vollmond",
      kind: "solarsystem",
      object: moonObj,
      mainRole: "final",
      firstNight: null,
      lastNight: null,
    });
    const crescent = project(21, {
      name: "Mond_Sichel",
      kind: "solarsystem",
      object: moonObj,
      mainRole: "final",
      firstNight: null,
      lastNight: null,
    });
    const imageDates = new Map<number, string>([
      [20, "2026-05-02"],
      [21, "2026-03-14"],
    ]);

    expect(posterYears([fullMoon, crescent], imageDates)).toEqual([2026]);

    const objects = posterObjects([fullMoon, crescent], 2026, new Map(), imageDates, {});
    expect(objects.map((o) => [o.key, o.date])).toEqual([
      ["ordner:mond_sichel", "2026-03-14"],
      ["ordner:mond_vollmond", "2026-05-02"],
    ]);
    expect(posterObjects([fullMoon, crescent], 2025, new Map(), imageDates, {})).toEqual([]);
  });

  it("schließt Projekte nur mit Stapel, andere unfertige Rollen und Art other aus", () => {
    const unfinishedRoles: (ImageRole | null)[] = [
      null,
      "stack",
      "masterstack",
      "sequence",
      "intermediate",
      "starless",
      "starmask",
      "channel",
    ];
    const projects: Project[] = unfinishedRoles.map((role, idx) =>
      project(idx + 1, {
        name: `Unfertig_${idx}`,
        object: skyObject(`OBJ_${idx}`),
        mainRole: role,
        firstNight: "2026-06-01",
        lastNight: "2026-06-01",
      }),
    );
    projects.push(
      project(99, {
        name: "Sonstiges",
        kind: "other",
        object: skyObject("OTHER"),
        mainRole: "final",
        firstNight: "2026-06-01",
        lastNight: "2026-06-01",
      }),
    );

    const firstNights = new Map<number, string>(projects.map((p) => [p.id, "2026-06-01"]));
    expect(posterYears(projects, new Map())).toEqual([]);
    expect(posterObjects(projects, 2026, firstNights, new Map(), {})).toEqual([]);
  });

  it("nimmt abgeleitete Bilder und jedes selbst festgelegte Hauptbild, aber nie einen Stapel", () => {
    expect(isPosterImage(project(1, { mainRole: "derived" }))).toBe(true);
    expect(isPosterImage(project(2, { mainRole: "sequence" }))).toBe(false);
    expect(isPosterImage(project(3, { mainRole: "sequence", mainImagePinned: true }))).toBe(true);
    expect(isPosterImage(project(4, { mainRole: "stack", mainImagePinned: true }))).toBe(false);
    expect(isPosterImage(project(5, { mainRole: "final", kind: "other" }))).toBe(false);
  });

  it("bietet auch Jahre zwischen erster und letzter Nacht an und übergeht unmögliche", () => {
    const long = project(1, { mainRole: "final", firstNight: "2024-11-10", lastNight: "2026-10-05" });
    expect(posterYears([long], new Map())).toEqual([2026, 2025, 2024]);
    const broken = project(2, { mainRole: "final" });
    expect(posterYears([broken], new Map([[2, "2999-01-01"]]))).toEqual([]);
  });

  it("erkennt leere und unmögliche Datumsangaben im Dateikopf", () => {
    expect(imageDay("2026-01-19T21:04:01.134")).toBe("2026-01-19");
    for (const value of ["", "08/10/2026", "2026-02-30", null, undefined]) expect(imageDay(value)).toBeNull();
  });
});

describe("arrange und moveTile", () => {
  function sampleObjects(): PosterObject[] {
    const defs: [string, string, number][] = [
      ["object:A", "2026-01-10", 1],
      ["object:B", "2026-02-10", 2],
      ["object:C", "2026-03-10", 3],
      ["object:D", "2026-04-10", 4],
      ["object:E", "2026-05-10", 5],
    ];
    return defs.map(([key, date, id]) => {
      const proj = project(id, { name: `Ordner_${id}`, mainRole: "final", firstNight: date });
      return { key, project: proj, choices: [proj], members: [id], date };
    });
  }

  it("übergeht unbekannte Schlüssel in picks, removed, order, hero und moveTile", () => {
    const p1 = project(1, { name: "Ordner_A", object: skyObject("A"), mainRole: "final", exposureS: 1000, firstNight: "2026-01-10" });
    const p2 = project(2, { name: "Ordner_B", object: skyObject("B"), mainRole: "final", exposureS: 2000, firstNight: "2026-02-10" });
    const firstNights = new Map<number, string>([
      [1, "2026-01-10"],
      [2, "2026-02-10"],
    ]);

    const objects = posterObjects(
      [p1, p2],
      2026,
      firstNights,
      new Map(),
      { "object:A": "GibtsNicht", "object:Unbekannt": "Ordner_A" },
    );
    expect(objects[0]?.project.id).toBe(1);

    const settings: PosterSettings = {
      ...emptySettings(),
      removed: ["object:Unbekannt"],
      order: ["object:Fehlt", "object:B", "object:B"],
      hero: "object:Unbekannt",
    };
    const seconds = new Map<string, number>([
      ["object:A", 3600],
      ["object:B", 3600],
    ]);

    const arr = arrange(objects, settings, seconds);
    // Gleichstand bei Belichtung → das frühere Objekt (A) wird Titelbild.
    expect(arr.hero?.key).toBe("object:A");
    expect(arr.tiles.map((t) => t.key)).toEqual(["object:B"]);
    expect(arr.removed).toEqual([]);

    // Unbekannter Schlüssel in moveTile ändert die Anordnung nicht.
    const unchangedOrder = moveTile(objects, arr, settings, "object:GibtsNicht", 0);
    const arrAfter = arrange(objects, { ...settings, order: unchangedOrder }, seconds);
    expect(arrAfter.hero?.key).toBe("object:A");
    expect(arrAfter.tiles.map((t) => t.key)).toEqual(["object:B"]);
  });

  it("wählt ein neues Titelbild, wenn das bisherige Titelbild herausgenommen wurde", () => {
    const objects = sampleObjects();
    const seconds = new Map<string, number>([
      ["object:A", 1000],
      ["object:B", 5000],
      ["object:C", 9000],
      ["object:D", 3000],
      ["object:E", 5000],
    ]);
    const settings: PosterSettings = {
      ...emptySettings(),
      hero: "object:C",
      removed: ["object:C"],
    };

    const arr = arrange(objects, settings, seconds);
    // C ist herausgenommen; B und E haben beide 5000 s → früheres Objekt B gewinnt.
    expect(arr.hero?.key).toBe("object:B");
    expect(arr.tiles.map((t) => t.key)).toEqual(["object:A", "object:D", "object:E"]);
    expect(arr.removed.map((r) => r.key)).toEqual(["object:C"]);

    // Alle herausgenommen → kein Titelbild, keine Kacheln.
    const allRemoved = arrange(objects, { ...emptySettings(), removed: objects.map((o) => o.key) }, seconds);
    expect(allRemoved.hero).toBeNull();
    expect(allRemoved.tiles).toEqual([]);
    expect(allRemoved.removed.map((r) => r.key)).toEqual(["object:A", "object:B", "object:C", "object:D", "object:E"]);
  });

  it("verschiebt Kacheln an Anfang, Ende und über das Titelbild hinweg bei leerer Ausgangsreihenfolge", () => {
    const objects = sampleObjects();
    const seconds = new Map<string, number>([["object:C", 9000]]);
    // Ausgangslage: Reihenfolge leer, Titelbild C (in der Mitte), D herausgenommen → Kacheln [A, B, E].
    const baseSettings: PosterSettings = {
      ...emptySettings(),
      hero: "object:C",
      removed: ["object:D"],
      order: [],
    };
    const baseArr = arrange(objects, baseSettings, seconds);
    expect(baseArr.hero?.key).toBe("object:C");
    expect(baseArr.tiles.map((t) => t.key)).toEqual(["object:A", "object:B", "object:E"]);

    // 1. E über das Titelbild hinweg an den Anfang (Index 0).
    const toStart = moveTile(objects, baseArr, baseSettings, "object:E", 0);
    expect(toStart).toEqual(["object:E", "object:A", "object:B", "object:C", "object:D"]);
    const arrStart = arrange(objects, { ...baseSettings, order: toStart }, seconds);
    expect(arrStart.tiles.map((t) => t.key)).toEqual(["object:E", "object:A", "object:B"]);
    expect(arrStart.hero?.key).toBe("object:C");

    // 2. A über das Titelbild hinweg ans Ende (Index zu groß → wird begrenzt).
    const toEnd = moveTile(objects, baseArr, baseSettings, "object:A", 99);
    expect(toEnd).toEqual(["object:B", "object:C", "object:D", "object:E", "object:A"]);
    const arrEnd = arrange(objects, { ...baseSettings, order: toEnd }, seconds);
    expect(arrEnd.tiles.map((t) => t.key)).toEqual(["object:B", "object:E", "object:A"]);

    // 3. Vorgänger des Titelbilds (B) ans Ende: Titelbild C und Herausgenommenes D bleiben hinter B.
    const movePredecessor = moveTile(objects, baseArr, baseSettings, "object:B", 2);
    expect(movePredecessor).toEqual(["object:A", "object:E", "object:B", "object:C", "object:D"]);
    const arrPred = arrange(objects, { ...baseSettings, order: movePredecessor }, seconds);
    expect(arrPred.tiles.map((t) => t.key)).toEqual(["object:A", "object:E", "object:B"]);

    // Wenn D wieder hereingenommen und A das Titelbild wird, stehen C und D weiterhin direkt hinter B.
    const restored = arrange(objects, { ...emptySettings(), hero: "object:A", order: movePredecessor }, seconds);
    expect(restored.tiles.map((t) => t.key)).toEqual(["object:E", "object:B", "object:C", "object:D"]);

    // 4. Negativer Index wird auf 0 begrenzt.
    const clampedNeg = moveTile(objects, baseArr, baseSettings, "object:E", -5);
    expect(arrange(objects, { ...baseSettings, order: clampedNeg }, seconds).tiles.map((t) => t.key)).toEqual([
      "object:E",
      "object:A",
      "object:B",
    ]);

    // 5. Titelbild steht ganz vorne (ohne Vorgänger): bleibt vorne, Kachel rückt an Index 0.
    const heroFirstSettings: PosterSettings = { ...emptySettings(), hero: "object:A" };
    const heroFirstArr = arrange(objects, heroFirstSettings, seconds);
    const movedWithLeadingHero = moveTile(objects, heroFirstArr, heroFirstSettings, "object:E", 0);
    expect(movedWithLeadingHero).toEqual(["object:A", "object:E", "object:B", "object:C", "object:D"]);
    expect(
      arrange(objects, { ...heroFirstSettings, order: movedWithLeadingHero }, seconds).tiles.map((t) => t.key),
    ).toEqual(["object:E", "object:B", "object:C", "object:D"]);
  });
});

describe("readSettings", () => {
  it("ersetzt null, Zahlen, Arrays und fehlende Werte durch die Vorgabe", () => {
    expect(readSettings(null)).toEqual(emptySettings());
    expect(readSettings(undefined)).toEqual(emptySettings());
    expect(readSettings(42)).toEqual(emptySettings());
    expect(readSettings("kaputt")).toEqual(emptySettings());
    expect(readSettings([])).toEqual(emptySettings());
    expect(readSettings({})).toEqual(emptySettings());
  });

  it("fängt falsche Typen in jedem Feld, NaN-Ausschnitte und überlange Titel ab", () => {
    const broken = {
      title: 123,
      removed: "object:A",
      order: { a: 1 },
      hero: 99,
      picks: ["object:A"],
      views: true,
    };
    expect(readSettings(broken)).toEqual(emptySettings());

    const mixed = readSettings({
      title: "Ä".repeat(80),
      removed: ["object:A", 12, "", null, "object:A", "object:B"],
      order: ["object:C", false, "object:A", "object:C"],
      hero: "object:B",
      picks: { "object:A": "Ordner_1", "object:B": 42, "object:C": "" },
      views: {
        "object:A": { zoom: Number.NaN, x: 0.5, y: 0.5 },
        "object:B": { zoom: 2, x: Number.POSITIVE_INFINITY, y: 0.5 },
        "object:C": { zoom: 2, x: 0.5, y: "0.5" },
        "object:D": "kein-objekt",
        "object:E": { zoom: 2.5, x: 0.3, y: 0.7 },
        "object:E#titel": { zoom: 99, x: -0.5, y: 1.5 },
      },
    });

    expect(mixed.title).toBe("Ä".repeat(60));
    expect(Array.from(mixed.title)).toHaveLength(60);
    expect(mixed.removed).toEqual(["object:A", "object:B"]);
    expect(mixed.order).toEqual(["object:C", "object:A"]);
    expect(mixed.hero).toBe("object:B");
    expect(mixed.picks).toEqual({ "object:A": "Ordner_1" });
    expect(mixed.views).toEqual({
      "object:E": { zoom: 2.5, x: 0.3, y: 0.7 },
      "object:E#titel": { zoom: 5, x: 0, y: 1 },
    });

    expect(readSettings({ title: "Sterne 2026", hero: "" })).toEqual({
      ...emptySettings(),
      title: "Sterne 2026",
      hero: null,
    });
    expect(DEFAULT_TITLE).toBe("Mein Astrojahr");
  });
});
