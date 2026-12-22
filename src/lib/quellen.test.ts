import { afterEach, describe, expect, it, vi } from "vitest";
import { type FieldObject, prepareField } from "./labels/prepare";
import {
  creditLines,
  DISTANCES,
  fullText,
  imprintText,
  SETTINGS_SOURCES,
  shortLine,
  sourceOfObject,
  SOURCES,
  STARS,
  type Use,
  usesOfItems,
} from "./quellen";
import type { Wcs } from "./sky/wcs";
import { type Annotations, type Density, drawAnnotations, planTools } from "./tafeln/annotationen";
import { type Format, type Kind, makeStage } from "./tafeln/layout";
import { legendRows, otherObjects } from "./tafeln/objekte";
import { drawPanel, type PanelContent, planPanel } from "./tafeln/tafel";

/** Breite wie bei Inter: im Mittel gut die halbe Schriftgröße je Zeichen. */
const measure = (text: string, size: number) => text.length * size * 0.55;

const ALL: Use[] = ["vizier:VII/20", "simbad", "openngc"];

describe("Quellen eines Objekts", () => {
  it("folgt der Kennung im Katalog", () => {
    expect(sourceOfObject({ id: "openngc:NGC7000", code: "NGC 7000" })).toBe("openngc");
    expect(sourceOfObject({ id: "vizier:VII/20:Sh2-155", code: "Sh2-155" })).toBe("vizier:VII/20");
    expect(sourceOfObject({ id: "vizier:VII/7A:LDN1760", code: "LDN 1760" })).toBe("vizier:VII/7A");
    expect(sourceOfObject({ id: "simbad:PNG291.3-26.2", code: "PN G291.3-26.2" })).toBe("simbad");
    expect(sourceOfObject({ id: "iau-csn:Vega", code: "Vega" })).toBe("iau");
    // B 33 steht in OpenNGC und bei Barnard. Es zählt, woher der Eintrag kommt.
    expect(sourceOfObject({ id: "openngc:B33", code: "B 33" })).toBe("openngc");
  });

  it("ohne Kennung entscheidet die Bezeichnung", () => {
    const cases: [string, Use][] = [
      ["M 31", "openngc"],
      ["C 20", "openngc"],
      ["IC 1805", "openngc"],
      ["Sh2-190", "vizier:VII/20"],
      ["LBN 654", "vizier:VII/9"],
      ["LDN 935", "vizier:VII/7A"],
      ["B 352", "vizier:VII/220A"],
      ["vdB 107", "vizier:VII/21"],
      ["PGC 2557", "vizier:VII/237"],
      ["Abell 39", "simbad"],
    ];
    for (const [code, use] of cases) expect(sourceOfObject({ id: "", code }), code).toBe(use);
  });

  it("fasst gleiche Quellen zusammen, Sterne zählen eigens", () => {
    const object = (id: string) => ({ source: { object: { id, code: "" } } });
    expect(usesOfItems([object("openngc:A"), object("openngc:B"), { source: { star: {} } }])).toEqual(["openngc", STARS]);
  });
});

describe("Kurzzeile", () => {
  it("nennt jede benutzte Quelle einmal in fester Reihenfolge", () => {
    expect(shortLine([...ALL, "vizier:VII/9", STARS])).toBe("Daten: OpenNGC (CC BY-SA 4.0), CDS/SIMBAD (ODbL 1.0), CDS/VizieR");
    expect(shortLine(["openngc"])).toBe("Daten: OpenNGC (CC BY-SA 4.0)");
    expect(shortLine([])).toBe("");
  });

  it("trägt im Bild alles, was die Lizenzen verlangen, mit Adressen im Klartext", () => {
    const text = imprintText(ALL).replaceAll("\u00a0", " ");
    // CC BY-SA 4.0, 3(a)(1): Urheber, Vermerk, Quelle, Lizenz mit Adresse, Änderung.
    for (const part of ["OpenNGC", "© 2023 Mattia Verga", "github.com/mattiaverga/OpenNGC", "CC BY-SA 4.0", "creativecommons.org/licenses/by-sa/4.0", "bearbeitet"])
      expect(text).toContain(part);
    // ODbL 1.0, 4.3: Datenbank und Lizenz, beide mit Adresse.
    for (const part of ["CDS/SIMBAD", "simbad.cds.unistra.fr", "ODbL 1.0", "opendatacommons.org/licenses/odbl/1-0"]) expect(text).toContain(part);
    expect(text).toContain("CDS/VizieR (doi.org/10.26093/cds/vizier)");
    expect(imprintText([])).toBe("");
    // Wer Copyleft- oder ODbL-Daten ergänzt, muss auch die Angabe fürs Bild schreiben.
    for (const id of ["openngc", "simbad", "vizier"] as const) expect(SOURCES[id]).toHaveProperty("imprint");
  });

  it("wird kleiner oder bricht um, aber nie gekürzt und nie mitten in einer Adresse", () => {
    const full = imprintText(ALL);
    expect(creditLines(ALL, 4000, 13, measure)).toEqual({ size: 13, lines: [full] });
    expect(creditLines(ALL, measure(full, 12), 13, measure)).toEqual({ size: 12, lines: [full] });
    const longest = Math.max(...full.split(" ").map((word) => word.length));
    for (let width = 60; width <= 2400; width += 13) {
      const { size, lines } = creditLines(ALL, width, 13, measure);
      expect(lines.join(" "), String(width)).toBe(full);
      for (const line of lines) expect(measure(line, size), `${width}: ${line}`).toBeLessThanOrEqual(Math.max(width, measure("x".repeat(longest), size)));
    }
    expect(creditLines([], 300, 13, measure).lines).toEqual([]);
  });
});

describe("Volltext", () => {
  it("nennt Urheber, Lizenz, Links und die benutzten Kataloge", () => {
    const text = fullText(["vizier:VII/9", "openngc", DISTANCES, "vizier:VII/20"]);
    const rows = text.split("\n");
    expect(rows).toHaveLength(4);
    expect(rows[0]).toBe("Datenquellen:");
    expect(rows[1]).toBe(
      "OpenNGC, © 2023 Mattia Verga (CC BY-SA 4.0, bearbeitet) · https://github.com/mattiaverga/OpenNGC · Lizenz: https://creativecommons.org/licenses/by-sa/4.0/deed.de",
    );
    expect(rows[2]).toContain("CDS/SIMBAD, Straßburg (Wenger et al. 2000, A&AS 143, 9) (ODbL 1.0) · https://simbad.cds.unistra.fr/");
    expect(rows[2]).toContain("https://opendatacommons.org/licenses/odbl/1-0/");
    expect(rows[3]).toBe(
      "CDS/VizieR, Straßburg (DOI 10.26093/cds/vizier): Sharpless 1959 (VII/20); Lynds 1965 (VII/9) · https://doi.org/10.26093/cds/vizier",
    );
    expect(fullText([])).toBe("");
  });

  it("ein unbekannter Katalog erscheint mit seiner Nummer statt zu fehlen", () => {
    expect(fullText(["vizier:VII/999"])).toContain(": VII/999 ·");
  });

  it("jede Quelle hat einen Link, die Einstellungen nennen Pflichtangaben", () => {
    for (const source of Object.values(SOURCES)) expect(source.url).toMatch(/^https:\/\//);
    const all = SETTINGS_SOURCES.flatMap(({ lines }) => lines).join("\n");
    for (const part of ["ODbL 1.0", "Open-Meteo.com (CC BY 4.0)", "NED-LVS", "Wikipedia (CC BY-SA 4.0)", "Ernie Wright", "Gaia DR4 (CC BY-NC 3.0 IGO)", "Hipparcos", "CC BY-NC-SA 4.0"])
      expect(all).toContain(part);
    expect(all).not.toMatch(/Mellinger|Aladin/);
  });
});

// Ab hier: Was steht wirklich auf einer Tafel? Gezeichnet wird auf eine Fläche, die nur Text mitschreibt.

interface Written {
  text: string;
  /** Linker und rechter Rand, Grundlinie und Schriftgröße in Tafelpixeln (ohne Skalierung der Namen) */
  left: number;
  right: number;
  y: number;
  size: number;
}

function recorder() {
  const written: Written[] = [];
  const state = { font: "10px x", textAlign: "left" };
  const size = () => Number(/(\d+(?:\.\d+)?)px/.exec(state.font)?.[1] ?? 10);
  const noop = () => {};
  const context = new Proxy(state as unknown as CanvasRenderingContext2D, {
    get(target, key) {
      if (key === "measureText") return (text: string) => ({ width: measure(text, size()) });
      if (key === "createLinearGradient") return () => ({ addColorStop: noop });
      if (key === "fillText")
        return (text: string, x: number, y: number) => {
          const width = measure(text, size());
          const left = state.textAlign === "right" ? x - width : state.textAlign === "center" ? x - width / 2 : x;
          written.push({ text, left, right: left + width, y, size: size() });
        };
      return key in target ? Reflect.get(target, key) : noop;
    },
  });
  return { context, written };
}

const WIDTH = 2000;
const HEIGHT = 1500;
const wcs: Wcs = {
  crval: [314, 44],
  crpix: [WIDTH / 2, HEIGHT / 2],
  cd: [[-0.001, 0], [0, 0.001]],
  width: WIDTH,
  height: HEIGHT,
  sip: null,
  top_down: true,
};

const entry = (id: string, code: string, ra: number, dec: number, baseScore: number, extra: Partial<FieldObject> = {}): FieldObject => ({
  id,
  code,
  name: null,
  kind: "nebula",
  kindLabel: "Nebel",
  constellation: "Schwan",
  ra,
  dec,
  magnitude: null,
  sizeArcmin: [12, 12],
  distanceLy: null,
  aliases: [],
  baseScore,
  positionAngle: null,
  outlines: [],
  ...extra,
});

const FIELD = {
  objects: [
    entry("openngc:NGC7000", "NGC 7000", 314, 44, 110, { distanceLy: 2000 }),
    entry("vizier:VII/20:Sh2-117", "Sh2-117", 314.6, 44.4, 90),
    entry("simbad:PNG1", "PN G1", 313.4, 43.6, 80),
    // Zu unwichtig für einen Namen: Ihre Quelle darf nicht auftauchen.
    entry("vizier:VII/237:PGC1", "PGC 1", 313.5, 44.4, 5, { kind: "galaxy", sizeArcmin: null }),
  ],
  stars: [{ name: "Deneb", designations: ["50 Cyg"], latinNames: ["50 Cygni"], constellation: "Schwan", ra: 313.8, dec: 44.5, magnitude: 1.3, baseScore: 120 }],
};

function setup(kind: Kind, format: Format, change: Partial<Annotations> = {}, content: Partial<PanelContent> = {}) {
  const { context, written } = recorder();
  vi.stubGlobal("document", { createElement: () => ({ getContext: () => recorder().context }) });
  const items = prepareField(FIELD, wcs, WIDTH, HEIGHT);
  const annotations: Annotations = {
    wcs, items, circles: [], names: false, density: "mittel", outlines: false, hidden: [], numbered: [], grid: false, compass: true, scale: true, ...change,
  };
  const full: PanelContent = {
    texts: { kind: "", code: "", name: "", aliases: "", copyright: "© 2026 Erika Mustermann" },
    object: { id: "openngc:NGC7000", code: "NGC 7000" },
    facts: [], info: [], shares: [], nights: [], steps: [], notes: "", totals: "", setup: "", others: [],
    legend: legendRows(annotations.numbered), summary: "", sections: { exposure: true, others: true, nights: true, steps: true }, ...content,
  };
  const layout = planPanel(context, kind, format, WIDTH / HEIGHT, full);
  const stage = makeStage(layout.stage, WIDTH, HEIGHT, 1, null);
  const draw = () => drawPanel(context, kind, format, layout, stage, { width: WIDTH, height: HEIGHT } as never, full, annotations);
  return { context, written, items, annotations, layout, stage, draw };
}

const fact = (key: string, section: "objekt" | "aufnahme" = "objekt") => ({ key, section, label: key, value: key });

describe("Quellen auf der Tafel", () => {
  afterEach(() => void vi.unstubAllGlobals());

  it("nur, was gezeigt wird", () => {
    expect(setup("vorlage", "16:9").draw()).toEqual([]);
    expect(setup("vorlage", "16:9", {}, { facts: [fact("belichtung", "aufnahme"), fact("sternbild")] }).draw()).toEqual([]);
    expect(setup("vorlage", "16:9", {}, { facts: [fact("helligkeit")] }).draw()).toEqual(["openngc"]);
    expect(setup("vorlage", "4:5", {}, { facts: [fact("entfernung")] }).draw()).toEqual([DISTANCES]);
    expect(setup("datenblatt", "passend", {}, { info: [fact("art"), fact("entfernung")] }).draw()).toEqual(["openngc", DISTANCES]);
    const { object, ...texts } = { object: null, kind: "Mond", code: "", name: "Mond", aliases: "", copyright: "" };
    expect(setup("vorlage", "16:9", {}, { object, texts }).draw()).toEqual([]);
  });

  it("Namen im Bild nach ihrer Herkunft, unwichtige Objekte zählen nicht", () => {
    const uses = setup("seitenleiste", "16:9", { names: true, density: "viele" }).draw();
    expect(uses.toSorted()).toEqual(["openngc", "simbad", "vizier:VII/20", STARS].toSorted());
    expect(setup("seitenleiste", "16:9", { names: true, hidden: ["sterne"] }).draw()).not.toContain(STARS);
    // Im schmalen Ausschnitt liegen Deneb und Sh2-117 außerhalb.
    expect(setup("vorlage", "4:5", { names: true, density: "viele" }).draw().toSorted()).toEqual(["openngc", "simbad"]);
  });

  it("Seitenleiste und Übersicht zählen ihre Listen mit", () => {
    const side = setup("seitenleiste", "16:9");
    const others = otherObjects(side.items, side.stage, "openngc:NGC7000");
    expect(setup("seitenleiste", "16:9", {}, { others }).draw().toSorted()).toEqual(["simbad", "vizier:VII/20", "vizier:VII/237"]);
    const numbered = side.items.filter((item) => item.name === "NGC 7000");
    expect(setup("uebersicht", "passend", { numbered }).draw().toSorted()).toEqual(["openngc", DISTANCES].toSorted());
  });

  it("rechnet dieselben Namen aus, die annotationen.ts zeichnet", () => {
    for (const kind of ["vorlage", "seitenleiste"] as const)
      for (const density of ["wenige", "mittel", "viele"] as Density[]) {
        const { context, written, annotations, layout, stage } = setup(kind, "16:9", { names: true, density });
        const tools = planTools(layout, stage, annotations);
        const shown = drawAnnotations(context, layout, stage, annotations, tools);
        const drawn = annotations.items.filter((item) => written.some(({ text }) => text === item.name)).map((item) => item.id);
        expect(drawn.length, `${kind} ${density}`).toBeGreaterThan(1);
        expect(shown.map((item) => item.id), `${kind} ${density}`).toEqual(drawn);
      }
  });

  it("die Quellenzeile steht vollständig auf jeder Tafel und berührt „© Name“ nicht", () => {
    const panels: [Kind, Format][] = [["vorlage", "16:9"], ["vorlage", "4:5"], ["seitenleiste", "16:9"], ["seitenleiste", "passend"], ["datenblatt", "passend"], ["uebersicht", "passend"]];
    for (const [kind, format] of panels)
      for (const copyright of ["", "© 2026 Erika Mustermann", "© 2026 Sternwarte Musterstadt, Erika Mustermann"]) {
        const label = `${kind} ${format} ${copyright}`;
        const side = setup("seitenleiste", "16:9");
        const change: Partial<Annotations> = kind === "uebersicht" ? { numbered: side.items } : { names: true, density: "viele" };
        const texts = { kind: "Nebel", code: "NGC 7000", name: "Nordamerikanebel", aliases: "C 20", copyright };
        const { written, layout, draw } = setup(kind, format, change, { texts, facts: [fact("entfernung")], info: [fact("entfernung")] });
        const uses = draw();
        const start = written.findIndex(({ text }) => text.startsWith("Daten: "));
        expect(start, label).toBeGreaterThanOrEqual(0);
        const lines: Written[] = [];
        while (lines.map(({ text }) => text).join(" ").length < imprintText(uses).length) lines.push(written[start + lines.length]!);
        expect(lines.map(({ text }) => text).join(" "), label).toBe(imprintText(uses));
        const name = copyright ? written.find(({ text }) => text === copyright)! : null;
        for (const line of lines) {
          expect(line.size, label).toBeGreaterThanOrEqual(9);
          expect(line.left, label).toBeGreaterThanOrEqual(layout.column?.x && kind === "seitenleiste" ? layout.column.x - 1 : 0);
          expect(line.right, label).toBeLessThanOrEqual(layout.width);
          expect(line.y, label).toBeLessThanOrEqual(layout.height - 4);
          if (name) expect(line.left >= name.right || line.y - line.size * 0.8 >= name.y, `${label}: ${line.text}`).toBe(true);
        }
      }
  });
});
