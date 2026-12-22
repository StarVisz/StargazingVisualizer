import { describe, expect, it } from "vitest";
import {
  chooseFull,
  dssOpacity,
  frameOpacity,
  greatCircle,
  matchRank,
  photosAt,
  placeLabels,
  searchForm,
  type LevelInput,
} from "./observatory";
import { separationDeg, type Wcs } from "./wcs";

/** 1° × 2° großes Foto um (ra, dec), Norden oben, Zeilen von unten gezählt. */
function photo(ra: number, dec: number, scale = 1): { wcs: Wcs; name: string } {
  return {
    name: `${ra}/${dec}/${scale}`,
    wcs: {
      width: 1000,
      height: 2000,
      crval: [ra, dec],
      crpix: [500.5, 1000.5],
      cd: [
        [-0.001 * scale, 0],
        [0, 0.001 * scale],
      ],
      sip: null,
      top_down: false,
    },
  };
}

describe("Überblendung", () => {
  it("zeigt DSS2 erst beim Hineinzoomen", () => {
    expect(dssOpacity(60)).toBe(0);
    expect(dssOpacity(40)).toBe(0);
    expect(dssOpacity(20)).toBe(1);
    expect(dssOpacity(2)).toBe(1);
    expect(dssOpacity(30)).toBeCloseTo(0.5, 5);
    expect(dssOpacity(25)).toBeGreaterThan(dssOpacity(35));
  });

  it("blendet Rahmen großer Fotos aus", () => {
    expect(frameOpacity(40)).toBe(1);
    expect(frameOpacity(140)).toBe(1);
    expect(frameOpacity(520)).toBe(0);
    expect(frameOpacity(2000)).toBe(0);
    expect(frameOpacity(300)).toBeGreaterThan(0);
    expect(frameOpacity(300)).toBeLessThan(1);
  });
});

describe("Großkreis", () => {
  it("bleibt bei kurzen Linien bei den Endpunkten", () => {
    expect(greatCircle([10, 20], [11, 20], 2)).toEqual([
      [10, 20],
      [11, 20],
    ]);
  });

  it("teilt lange Linien in gleich lange Stücke auf dem Großkreis", () => {
    const points = greatCircle([0, 0], [90, 0], 10);
    expect(points).toHaveLength(10);
    expect(points.at(0)?.[0]).toBeCloseTo(0, 9);
    expect(points.at(-1)?.[0]).toBeCloseTo(90, 9);
    for (const [, dec] of points) expect(dec).toBeCloseTo(0, 9);
    points.slice(1).forEach((point, i) => expect(separationDeg(points[i]!, point)).toBeCloseTo(10, 6));
  });

  it("geht über den Nullpunkt der Rektaszension", () => {
    const points = greatCircle([350, 10], [10, 10], 5);
    for (const [ra] of points) expect(ra < 11 || ra > 349).toBe(true);
    expect(points.length).toBeGreaterThan(3);
  });
});

describe("volle Auflösung", () => {
  const input = (key: number, screenSize: number, full = false, visible = true): LevelInput => ({
    key,
    visible,
    screenSize,
    smallSize: 1000,
    full,
  });

  it("nimmt nur sichtbare Fotos, deren kleine Stufe zu stark vergrößert würde", () => {
    expect(chooseFull([input(1, 900), input(2, 1300), input(3, 5000, false, false)])).toEqual(new Set([2]));
  });

  it("nimmt höchstens drei, die größten zuerst", () => {
    const chosen = chooseFull([input(1, 1300), input(2, 4000), input(3, 2500), input(4, 1900), input(5, 1250)]);
    expect(chosen).toEqual(new Set([2, 3, 4]));
  });

  it("hält eine geladene volle Stufe gegen kleines Wackeln", () => {
    expect(chooseFull([input(1, 1000, true)])).toEqual(new Set([1]));
    expect(chooseFull([input(1, 1000, false)])).toEqual(new Set());
    expect(chooseFull([input(1, 700, true)])).toEqual(new Set());
  });
});

describe("Klick auf Fotos", () => {
  it("findet alle Fotos an der Stelle, das kleinste zuerst", () => {
    const big = photo(300, 40, 3);
    const small = photo(300.2, 40.1, 1);
    const elsewhere = photo(80, -5);
    expect(photosAt([big, elsewhere, small], 300.2, 40.1).map((p) => p.name)).toEqual([small.name, big.name]);
    expect(photosAt([big, elsewhere, small], 120, 0)).toEqual([]);
  });

  it("findet nichts auf der abgewandten Himmelsseite", () => {
    expect(photosAt([photo(10, 0)], 190, 0)).toEqual([]);
  });
});

describe("Namen der Fotos", () => {
  const box = (left: number, top: number, size = 40) => ({ left, top, right: left + size, bottom: top + size });

  it("setzt den Namen unter den Rahmen, wenn Platz ist", () => {
    const placed = placeLabels([{ key: 1, text: "Herz", width: 30, height: 14, box: box(100, 100) }], 800, 600);
    expect(placed).toEqual([{ key: 1, text: "Herz", x: 105, y: 146 }]);
  });

  it("weicht nach oben aus und lässt weg, was nirgends Platz hat", () => {
    const requests = [
      { key: 1, text: "A", width: 60, height: 14, box: box(100, 100) },
      { key: 2, text: "B", width: 60, height: 14, box: box(100, 100) },
      { key: 3, text: "C", width: 60, height: 14, box: box(100, 100) },
      { key: 4, text: "D", width: 60, height: 14, box: box(100, 100) },
      { key: 5, text: "E", width: 60, height: 14, box: box(100, 100) },
    ];
    const placed = placeLabels(requests, 800, 600);
    expect(placed.map((label) => label.key)).toEqual([1, 2, 3, 4]);
    placed.forEach((a, i) =>
      placed.slice(i + 1).forEach((b) => {
        const apart = a.x + 60 <= b.x || b.x + 60 <= a.x || a.y + 14 <= b.y || b.y + 14 <= a.y;
        expect(apart).toBe(true);
      }),
    );
  });

  it("bleibt im Bild", () => {
    const placed = placeLabels([{ key: 1, text: "Rand", width: 80, height: 14, box: box(0, 570, 20) }], 800, 600);
    expect(placed).toHaveLength(1);
    const [label] = placed;
    expect(label!.y + 14).toBeLessThanOrEqual(600);
    expect(label!.x).toBeGreaterThanOrEqual(0);
  });
});

describe("Suche nach eigenen Fotos", () => {
  it("vergleicht ohne Rücksicht auf Schreibweise und Umlaute", () => {
    expect(searchForm("Elefantenrüssel-Nebel")).toBe("elefantenruesselnebel");
    expect(searchForm("NGC 7000")).toBe("ngc7000");
  });

  it("bewertet gleich vor Anfang vor enthalten", () => {
    expect(matchRank(["Herznebel", "IC 1805"], "ic1805")).toBe(0);
    expect(matchRank(["Herznebel"], "herz")).toBe(1);
    expect(matchRank(["Nordamerikanebel"], "amerika")).toBe(2);
    expect(matchRank(["Nordamerikanebel"], "am")).toBeNull();
    expect(matchRank(["Herznebel", null, undefined], "")).toBeNull();
    expect(matchRank(["Elefantenrüsselnebel"], "elefantenruessel")).toBe(1);
  });
});
