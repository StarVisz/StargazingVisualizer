import { describe, expect, it } from "vitest";
import { catalogLegend, posterLayout, sheetSize } from "../galaxien";
import type { ImageRow, ProjectCard, SessionRow, SkyObject } from "../types";
import { collectInfo, fieldText, filterShares, nightLines, processingSteps, projectSteps } from "./inhalt";
import { defaultFormat, layoutPanel, makeStage, toPanel } from "./layout";

const card: ProjectCard = {
  id: 1,
  name: "Heartnebula",
  title: null,
  kind: "deepsky",
  objectCode: "IC 1805",
  center: null,
  mainImage: null,
  mainImagePinned: false,
  imageCount: 1,
  exposure: {
    seconds: 31_860,
    count: 1919,
    byFilter: [
      { filter: "IRCUT", seconds: 1800, count: 90 },
      { filter: "LP", seconds: 30_060, count: 1829 },
    ],
  },
  nights: 2,
  firstNight: "2026-02-25",
  lastNight: "2026-11-04",
  lights: "local",
  libraryBytes: 0,
  archiveBytes: 0,
  changedMs: 0,
  status: "open",
  statusMs: null,
  reopenedMs: null,
  rejected: { seconds: 0, count: 0, byFilter: [] },
};

const object: SkyObject = {
  id: "ic1805",
  code: "IC 1805",
  name: "Herznebel",
  kind: "Cl+N",
  kindLabel: "Sternhaufen mit Nebel",
  constellation: "Kassiopeia",
  ra: 38.175,
  dec: 61.45,
  magnitude: 6.5,
  sizeArcmin: [60, 60],
  distanceLy: 6600,
  aliases: ["LBN 654"],
};

const image: ImageRow = {
  id: 7,
  relPath: "Heartnebula/final.fit",
  role: "final",
  sizeBytes: 1,
  modifiedMs: 0,
  width: 4196,
  height: 7531,
  filter: null,
  stackCount: 2530,
  dateObs: null,
  program: "Siril 1.4.4",
  wcs: null,
  wcsSource: null,
  scaleArcsec: 1.84,
  northAngle: -3.4,
  field: [2.14, 3.85],
  history: ["GHS LINEARE BP: 0.02"],
  isLinear: false,
  error: null,
};

const session = (night: string, filter: string, count: number, exposureS: number, moon: number): SessionRow => ({
  night,
  filter,
  exposureS,
  gain: 200,
  camera: "Seestar S30 Pro",
  count,
  seconds: count * exposureS,
  tempMinC: -2,
  tempMaxC: 25,
  first: null,
  last: null,
  sky: { moonIllumination: moon, moonSeparation: 41, moonUp: 0.5, altitudeMin: 30, altitudeMax: 80, dark: 1, siteCorrected: 0 },
});

describe("Inhalt der Tafeln", () => {
  const sessions = [session("2026-02-25", "LP", 654, 10, 0.65), session("2026-11-04", "LP", 1175, 20, 0.2), session("2026-11-04", "IRCUT", 90, 20, 0.2)];
  const rows = collectInfo({ card, object, image, images: [image], sessions, sharpness: "2,8″" });
  const value = (key: string) => rows.find((row) => row.key === key)?.value;

  it("liefert alle Angaben deutsch formatiert", () => {
    expect(value("entfernung")).toBe("≈ 6,6 Tsd. Lj");
    expect(value("groesse")).toBe("1,0°");
    expect(value("position")).toBe("2h 32m 42s · +61° 27′");
    expect(value("belichtung")).toBe("8 h 51 min");
    expect(value("aufnahmen")).toBe("1.919 (10–20 s)");
    expect(value("naechte")).toBe("2 · 25. Feb. 2026 – 4. Nov. 2026");
    expect(value("filter")).toBe("Dualband 8 h 21 min · Breitband 30 min");
    expect(value("sensor")).toBe("−2 bis 25 °C");
    expect(value("bildfeld")).toBe("2,1° × 3,9°");
    expect(value("drehung")).toBe("−3°");
    expect(value("bildgroesse")).toBe("4.196 × 7.531 px");
    expect(value("schaerfe")).toBe("2,8″");
    expect(value("dunkel")).toBe("100 % der Belichtung");
  });

  it("verrät den Aufnahmeort nicht: keine Objekthöhe", () => {
    expect(rows.some((row) => /höhe/i.test(row.label))).toBe(false);
    expect(rows.some((row) => row.value.includes("80°"))).toBe(false);
  });

  it("lässt fehlende Werte weg", () => {
    const bare = collectInfo({ card: { ...card, exposure: { seconds: 0, count: 0, byFilter: [] }, nights: 0 }, object: null, image: { ...image, field: null, scaleArcsec: null, northAngle: null }, images: [], sessions: [], sharpness: null });
    expect(bare.map((row) => row.key)).toEqual(["bildgroesse", "stack", "programm"]);
  });

  it("Mond gewichtet nach Belichtung", () => {
    // 6540 s bei 65 %, 25.300 s bei 20 %
    expect(value("mond")).toBe("Ø 29 % beleuchtet");
  });

  it("Nächte und Filteranteile", () => {
    const nights = nightLines(sessions);
    expect(nights.map((night) => [night.night, night.filters, night.frames])).toEqual([
      ["2026-02-25", "Dualband", "654 × 10 s"],
      ["2026-11-04", "Dualband, Breitband", "1.265 × 20 s"],
    ]);
    const shares = filterShares(card);
    expect(shares.map((share) => share.label)).toEqual(["Dualband", "Breitband"]);
    expect(shares[0]!.share).toBeCloseTo(30_060 / 31_860);
  });

  it("Bildfeld in Grad, Bogenminuten oder Bogensekunden", () => {
    expect(fieldText(1.3, 0.7)).toBe("1,3° × 0,7°");
    expect(fieldText(0.7, 0.4)).toBe("42′ × 24′");
    expect(fieldText(0.1, 0.05)).toBe("6,0′ × 3,0′");
  });

  it("Bearbeitungsschritte aus Sirils Verlauf", () => {
    const history = [
      "mean stacking with winsorized sigma clipping rejection",
      "Beschneiden (x=551, y=464, w=4145, h=7277)",
      "Beschneiden (x=551, y=464, w=4145, h=7277)",
      "ICC Farbprofil entfernt",
      "Photometrische Farbkalibrierung (Algorithmus: PCC)",
      "GraXpert AI denoise: strength 0.90",
      "VeraLux v1.5.2 Stretch",
      "Curves Transformation with 6 points",
      "SCNR (Typ=Durchschnittlich neutral)",
    ];
    expect(processingSteps(history)).toEqual(["Stacking", "Zuschnitt", "Farbkalibrierung", "Entrauschen", "Streckung", "Kurven", "Grünreduktion"]);
    // Das fertige Bild hat nur den letzten Schritt, der Stack den ganzen Verlauf.
    expect(projectSteps(image, [image, { ...image, id: 8, history }])).toHaveLength(7);
  });
});

describe("Raster der Tafeln", () => {
  it("Vorlage hat feste Größen und hält den Text frei", () => {
    const wide = layoutPanel("vorlage", "16:9", 1.5);
    expect([wide.width, wide.height]).toEqual([1920, 1080]);
    expect(wide.blocked[0]!.x).toBe(1336);
    const tall = layoutPanel("vorlage", "4:5", 1.5);
    expect([tall.width, tall.height]).toEqual([1080, 1350]);
  });

  it("passende Seitenleiste folgt dem Seitenverhältnis des Fotos", () => {
    const layout = layoutPanel("seitenleiste", "passend", 4196 / 7531);
    expect(layout.stage.height).toBe(1136);
    expect(layout.stage.width).toBe(Math.round(1136 * (4196 / 7531)));
    expect(layout.column!.x).toBeGreaterThan(layout.stage.x + layout.stage.width);
    expect(defaultFormat("seitenleiste", 0.56)).toBe("passend");
    expect(defaultFormat("seitenleiste", 1.6)).toBe("16:9");
  });

  it("Datenblatt wächst mit seinen Karten, hohe Bilder stehen links", () => {
    const tall = layoutPanel("datenblatt", "passend", 0.56, 2000);
    expect(tall.column!.x).toBeGreaterThan(tall.stage.x + tall.stage.width);
    expect(tall.height).toBe(232 + 2000 + 96);
    const wide = layoutPanel("datenblatt", "passend", 1.5, 600);
    expect(wide.column!.y).toBeGreaterThan(wide.stage.y + wide.stage.height);
  });

  it("Bühne füllt die Fläche und lässt keinen leeren Rand", () => {
    const rect = { x: 32, y: 32, width: 1288, height: 1016 };
    const stage = makeStage(rect, 4000, 2000, 1, { cx: 0, cy: 0 });
    const [left, top] = toPanel(stage, 0, 0);
    expect(left).toBeCloseTo(32);
    expect(top).toBeLessThanOrEqual(32);
    const [right, bottom] = toPanel(stage, 4000, 2000);
    expect(right).toBeGreaterThanOrEqual(32 + 1288 - 1e-9);
    expect(bottom).toBeCloseTo(32 + 1016);
  });

  it("Galaxien-Poster: Foto über den Kacheln, hohe Fotos begrenzt", () => {
    const layout = posterLayout(4145, 7277, 120);
    const [sheetWidth, sheetHeight] = sheetSize(120);
    expect(layout.width).toBe(sheetWidth);
    expect(layout.image.height).toBeLessThanOrEqual(2600);
    expect(layout.sheetTop).toBeGreaterThan(layout.image.y + layout.image.height);
    expect(layout.height).toBe(layout.sheetTop + sheetHeight + 64);
    expect(catalogLegend(["MESSIER 031", "2MASX J00372055+4238419", "WISEA J004000.00+410000.0"]).map((entry) => entry.label)).toEqual([
      "Messier",
      "2MASX",
      "andere",
    ]);
  });
});
