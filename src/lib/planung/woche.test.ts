import { describe, expect, it } from "vitest";
import { HOUR_MS } from "./nacht";
import type { PlanNight, Span, TargetNight, TonightTarget, WeatherHour } from "./types";
import {
  axisTicks,
  axisX,
  certainty,
  chanceCells,
  clearTargets,
  clearText,
  clockMinute,
  halfHour,
  nightState,
  noonMs,
  overlapMs,
  spanText,
  weekAxis,
} from "./woche";
import type { ChanceHour, ClearSpan, WeekAxis } from "./woche";

const MINUTE_MS = 60_000;

// Ortszeit des Rechners: Zeitpunkte wie in nacht.test.ts selbst in Ortszeit bauen.
const local = (year: number, month: number, day: number, hour: number, minute = 0, second = 0) =>
  new Date(year, month - 1, day, hour, minute, second).getTime();

function makeNight(
  night: string,
  sunset: number | null,
  sunrise: number | null,
  fromMs = local(2026, 12, 19, 18, 19),
  toMs = local(2026, 12, 20, 6, 16),
): PlanNight {
  return {
    night,
    kind: "dark",
    fromMs,
    toMs,
    twilight: {
      sunset,
      civilDusk: null,
      nauticalDusk: null,
      astronomicalDusk: fromMs,
      astronomicalDawn: toMs,
      nauticalDawn: null,
      civilDawn: null,
      sunrise,
    },
    moonIllumination: 0.5,
    moonWaxing: true,
    moonUp: [],
  };
}

function makeTargetNight(spans: Span[]): TargetNight {
  const usableMs = spans.reduce((sum, span) => sum + (span.toMs - span.fromMs), 0);
  const first = spans[0];
  return {
    usableMs,
    spans,
    best: first ? { unixMs: first.fromMs, altitude: 60, azimuth: 180 } : null,
    meanAltitude: first ? 55 : null,
    moonSeparation: 90,
    moonUp: 0,
  };
}

function makeTarget(
  id: string,
  options: {
    certain?: boolean;
    total?: number;
    sureSpans?: Span[];
    newSpans?: Span[];
  } = {},
): TonightTarget {
  const sureSpans = options.sureSpans ?? [];
  const newSpans = options.newSpans ?? [];
  return {
    object: {
      id,
      code: id,
      name: id,
      kind: "nebula",
      kindLabel: "Nebel",
      constellation: "Ori",
      ra: 83.8,
      dec: -5.4,
      magnitude: 4,
      sizeArcmin: [60, 40],
      distanceLy: 1344,
      aliases: [],
    },
    filter: "LP",
    class: "bright",
    projects: [],
    inside: null,
    sure: makeTargetNight(sureSpans),
    new: makeTargetNight(newSpans),
    certain: options.certain ?? true,
    rating: {
      total: options.total ?? 50,
      time: 50,
      altitude: 50,
      moon: 50,
      size: 50,
      appeal: 50,
    },
    fill: 0.5,
    altitudes: [],
  };
}

function weatherHour(unixMs: number, clouds: number | null): WeatherHour {
  return {
    unixMs,
    clouds,
    cloudsLow: null,
    cloudsMid: null,
    cloudsHigh: null,
    temperature: null,
    dewPoint: null,
    wind: null,
    rainProbability: null,
  };
}

describe("Uhrzeit auf der gemeinsamen Leiste", () => {
  it("liefert 12 Uhr mittags Ortszeit als Unix-Millisekunden", () => {
    expect(noonMs("2026-12-19")).toBe(local(2026, 12, 19, 12, 0));
    expect(noonMs("2026-12-31")).toBe(local(2026, 12, 31, 12, 0));
    expect(noonMs("2026-03-29")).toBe(local(2026, 3, 29, 12, 0));
    expect(noonMs("2026-10-25")).toBe(local(2026, 10, 25, 12, 0));
    expect(Number.isNaN(noonMs(""))).toBe(true);
  });

  it("rechnet 2 Uhr und 14 Uhr sowie Sekunden und Grenzen nach der Wanduhr", () => {
    expect(clockMinute("2026-12-19", local(2026, 12, 19, 14, 0))).toBe(120);
    expect(clockMinute("2026-12-20", local(2026, 12, 21, 2, 0))).toBe(840);
    expect(clockMinute("2026-12-19", local(2026, 12, 20, 2, 0))).toBe(840);
    expect(clockMinute("2026-12-19", local(2026, 12, 19, 18, 0))).toBe(360);
    expect(clockMinute("2026-12-19", local(2026, 12, 20, 6, 0))).toBe(1080);
    expect(clockMinute("2026-12-19", local(2026, 12, 20, 0, 0))).toBe(720);
    expect(clockMinute("2026-12-19", local(2026, 12, 19, 12, 0))).toBe(0);
    expect(clockMinute("2026-12-19", local(2026, 12, 20, 12, 0))).toBe(1440);
    expect(clockMinute("2026-12-19", local(2026, 12, 19, 11, 30))).toBe(-30);
    expect(clockMinute("2026-12-19", local(2026, 12, 19, 23, 30, 30))).toBe(690.5);
    expect(clockMinute("2026-12-19", local(2026, 12, 20, 2, 15, 15))).toBe(855.25);
  });

  it("hält die Uhrzeit auch über Zeitumstellung und Jahreswechsel an derselben Stelle", () => {
    expect(clockMinute("2026-03-28", local(2026, 3, 29, 6, 0))).toBe(1080);
    expect(clockMinute("2026-10-24", local(2026, 10, 25, 2, 0))).toBe(840);
    expect(clockMinute("2026-10-24", local(2026, 10, 25, 6, 0))).toBe(1080);
    expect(clockMinute("2026-12-31", local(2027, 1, 1, 2, 0))).toBe(840);
    expect(Number.isNaN(clockMinute("", local(2026, 12, 19, 20, 0)))).toBe(true);
  });
});

describe("Achse und Stundenmarken", () => {
  it("spannt die Leiste vom frühesten Sonnenuntergang bis zum spätesten Sonnenaufgang", () => {
    const nights = [
      makeNight("2026-10-20", local(2026, 10, 20, 18, 25), local(2026, 10, 21, 7, 5)),
      makeNight("2026-10-26", local(2026, 10, 26, 16, 40), local(2026, 10, 27, 6, 50)),
      makeNight("2026-10-23", local(2026, 10, 23, 17, 50), local(2026, 10, 24, 8, 15)),
    ];
    // Frühester Untergang 16:40 -> 16 Uhr (240), spätester Aufgang 8:15 -> 9 Uhr (1260)
    expect(weekAxis(nights)).toEqual({ from: 240, to: 1260 });
  });

  it("rundet exakte volle Stunden nicht unnötig aus und greift ohne Sonnenzeiten auf fromMs/toMs zurück", () => {
    const exact = [makeNight("2026-12-19", local(2026, 12, 19, 17, 0), local(2026, 12, 20, 8, 0))];
    expect(weekAxis(exact)).toEqual({ from: 300, to: 1200 });

    const noSun = [
      makeNight(
        "2026-06-21",
        null,
        null,
        local(2026, 6, 21, 22, 20),
        local(2026, 6, 22, 3, 40),
      ),
    ];
    // 22:20 - 1 h = 21:20 -> 21 Uhr (540), 3:40 + 1 h = 4:40 -> 5 Uhr (1020)
    expect(weekAxis(noSun)).toEqual({ from: 540, to: 1020 });
    expect(weekAxis([])).toEqual({ from: 300, to: 1200 });
  });

  it("bildet Minuten auf Pixel ab und begrenzt auf den Rand", () => {
    const axis: WeekAxis = { from: 300, to: 1200 };
    expect(axisX(axis, 300, 900)).toBe(0);
    expect(axisX(axis, 750, 900)).toBe(450);
    expect(axisX(axis, 1200, 900)).toBe(900);
    expect(axisX(axis, 100, 900)).toBe(0);
    expect(axisX(axis, 1500, 900)).toBe(900);
    expect(axisX({ from: 300, to: 300 }, 300, 900)).toBe(0);
    expect(axisX(axis, 600, 0)).toBe(0);
  });

  it("setzt volle Stunden und schaltet bei wenig Platz auf jede vierte Stunde um", () => {
    const axis: WeekAxis = { from: 300, to: 1200 };
    const wide = axisTicks(axis, 600);
    expect(wide.map((tick) => tick.minute)).toEqual([
      300, 360, 420, 480, 540, 600, 660, 720, 780, 840, 900, 960, 1020, 1080, 1140, 1200,
    ]);
    expect(wide.filter((tick) => tick.label !== null).map((tick) => tick.label)).toEqual([
      "18", "20", "22", "0", "2", "4", "6",
    ]);

    // 120 / 900 * 255 = 34 px je zwei Stunden (Grenze), bei 254 px darunter.
    expect(axisTicks(axis, 255).filter((tick) => tick.label !== null).map((tick) => tick.label)).toEqual([
      "18", "20", "22", "0", "2", "4", "6",
    ]);
    expect(axisTicks(axis, 254).filter((tick) => tick.label !== null).map((tick) => tick.label)).toEqual([
      "20", "0", "4",
    ]);
    expect(axisTicks(axis, 200).filter((tick) => tick.label !== null).map((tick) => tick.label)).toEqual([
      "20", "0", "4",
    ]);
  });

  it("unterdrückt Beschriftungen näher als 8 px am Rand und bleibt bei leerer Achse leer", () => {
    // 18 Uhr liegt bei x = 5 px (< 8 px), 6 Uhr bei x = width.
    const nearEdge = axisTicks({ from: 350, to: 1080 }, 365);
    expect(nearEdge.find((tick) => tick.minute === 360)?.label).toBeNull();
    expect(nearEdge.find((tick) => tick.minute === 480)?.label).toBe("20");
    expect(nearEdge.find((tick) => tick.minute === 1080)?.label).toBeNull();
    expect(axisTicks({ from: 300, to: 300 }, 500)).toEqual([]);
    expect(axisTicks({ from: 300, to: 1200 }, 0)).toEqual([]);
  });
});

describe("Texte für klare Fenster und Sicherheit", () => {
  it("rundet Uhrzeiten auf halbe Stunden", () => {
    expect(halfHour(local(2026, 12, 19, 23, 0))).toBe("23");
    expect(halfHour(local(2026, 12, 20, 3, 30))).toBe("3:30");
    expect(halfHour(local(2026, 12, 20, 0, 0))).toBe("0");
    expect(halfHour(local(2026, 12, 19, 18, 30))).toBe("18:30");
    expect(halfHour(local(2026, 12, 19, 23, 14))).toBe("23");
    expect(halfHour(local(2026, 12, 19, 23, 15))).toBe("23:30");
    expect(halfHour(local(2026, 12, 19, 23, 44))).toBe("23:30");
    expect(halfHour(local(2026, 12, 19, 23, 45))).toBe("0");
  });

  it("formatiert ein Fenster und fängt zusammenfallende Zeiten ab", () => {
    expect(spanText({ fromMs: local(2026, 12, 19, 23, 0), toMs: local(2026, 12, 20, 3, 30) })).toBe("23 bis 3:30 Uhr");
    expect(spanText({ fromMs: local(2026, 12, 20, 2, 5), toMs: local(2026, 12, 20, 2, 12) })).toBe("gegen 2 Uhr");
    expect(spanText({ fromMs: local(2026, 12, 20, 2, 20), toMs: local(2026, 12, 20, 2, 40) })).toBe("gegen 2:30 Uhr");
  });

  it("beschreibt null, ein, zwei, drei Fenster und die ganze Nacht", () => {
    const night = { fromMs: local(2026, 12, 19, 18, 30), toMs: local(2026, 12, 20, 6, 0) };
    const span = (fromMs: number, toMs: number): ClearSpan => ({ fromMs, toMs, chance: 0.8 });

    expect(clearText([], night)).toBe("");

    // Bis auf genau 30 Minuten an beiden Rändern gefüllt
    expect(clearText([span(local(2026, 12, 19, 19, 0), local(2026, 12, 20, 5, 30))], night)).toBe("die ganze Nacht");
    // 31 Minuten Abstand an einem Rand reicht nicht für die ganze Nacht
    expect(clearText([span(local(2026, 12, 19, 19, 1), local(2026, 12, 20, 5, 30))], night)).toBe("19 bis 5:30 Uhr");
    expect(clearText([span(local(2026, 12, 19, 19, 0), local(2026, 12, 20, 5, 29))], night)).toBe("19 bis 5:30 Uhr");
    expect(clearText([span(local(2026, 12, 19, 23, 0), local(2026, 12, 20, 3, 30))], night)).toBe("23 bis 3:30 Uhr");

    expect(
      clearText(
        [
          span(local(2026, 12, 19, 19, 0), local(2026, 12, 19, 21, 0)),
          span(local(2026, 12, 20, 1, 0), local(2026, 12, 20, 5, 0)),
        ],
        night,
      ),
    ).toBe("19 bis 21 und 1 bis 5 Uhr");

    // Drei Fenster: die beiden längsten (3 h und 2 h) in zeitlicher Reihenfolge, das mittlere (1 h) fällt weg.
    expect(
      clearText(
        [
          span(local(2026, 12, 19, 19, 0), local(2026, 12, 19, 21, 0)),
          span(local(2026, 12, 19, 22, 0), local(2026, 12, 19, 23, 0)),
          span(local(2026, 12, 20, 1, 0), local(2026, 12, 20, 4, 0)),
        ],
        night,
      ),
    ).toBe("19 bis 21 und 1 bis 4 Uhr");
  });

  it("ordnet Sicherheiten den vier Stufen zu", () => {
    expect(certainty(1)).toEqual({ level: "sure", label: "ziemlich sicher" });
    expect(certainty(0.75)).toEqual({ level: "sure", label: "ziemlich sicher" });
    expect(certainty(0.74)).toEqual({ level: "likely", label: "wahrscheinlich" });
    expect(certainty(0.55)).toEqual({ level: "likely", label: "wahrscheinlich" });
    expect(certainty(0.54)).toEqual({ level: "maybe", label: "noch unsicher" });
    expect(certainty(0)).toEqual({ level: "maybe", label: "noch unsicher" });
    expect(certainty(null)).toEqual({ level: "plain", label: "laut Vorhersage" });
  });
});

describe("Überlappung und passende Ziele", () => {
  it("summiert gemeinsame Zeiten zweier aufsteigender Zeitraumlisten", () => {
    expect(overlapMs([], [{ fromMs: 0, toMs: 100 }])).toBe(0);
    expect(overlapMs([{ fromMs: 0, toMs: 100 }], [])).toBe(0);
    expect(overlapMs([{ fromMs: 0, toMs: 10 }], [{ fromMs: 10, toMs: 20 }])).toBe(0);
    expect(overlapMs([{ fromMs: 0, toMs: 20 }], [{ fromMs: 5, toMs: 15 }])).toBe(10);
    expect(
      overlapMs(
        [
          { fromMs: 0, toMs: 30 },
          { fromMs: 40, toMs: 80 },
        ],
        [
          { fromMs: 10, toMs: 20 },
          { fromMs: 25, toMs: 50 },
          { fromMs: 70, toMs: 80 },
        ],
      ),
    ).toBe(35);
  });

  it("filtert unter 30 Minuten weg und halbiert die Grenze bei kurzem klarem Fenster", () => {
    const start = local(2026, 12, 19, 22, 0);
    const longClear: ClearSpan[] = [{ fromMs: start, toMs: start + 2 * HOUR_MS, chance: 0.8 }];
    const targets = [
      makeTarget("kurz", { sureSpans: [{ fromMs: start, toMs: start + 29 * MINUTE_MS }] }),
      makeTarget("grenze", { sureSpans: [{ fromMs: start, toMs: start + 30 * MINUTE_MS }] }),
    ];
    expect(clearTargets(targets, longClear).map((entry) => [entry.target.object.id, entry.clearMs])).toEqual([
      ["grenze", 30 * MINUTE_MS],
    ]);

    // 40 Minuten klar -> mindestens 20 Minuten nötig
    const shortClear: ClearSpan[] = [{ fromMs: start, toMs: start + 40 * MINUTE_MS, chance: 0.7 }];
    const shortTargets = [
      makeTarget("knapp-weg", { sureSpans: [{ fromMs: start, toMs: start + 19 * MINUTE_MS }] }),
      makeTarget("haelfte", { sureSpans: [{ fromMs: start, toMs: start + 20 * MINUTE_MS }] }),
    ];
    expect(clearTargets(shortTargets, shortClear).map((entry) => [entry.target.object.id, entry.clearMs])).toEqual([
      ["haelfte", 20 * MINUTE_MS],
    ]);

    expect(clearTargets(targets, [])).toEqual([]);
    expect(clearTargets([], longClear)).toEqual([]);
  });

  it("sortiert sichere vor neue Ziele, gewichtet nach Anteil und hält Gleichstand stabil", () => {
    const start = local(2026, 12, 19, 22, 0);
    const clear: ClearSpan[] = [{ fromMs: start, toMs: start + 4 * HOUR_MS, chance: 0.9 }];
    const fullSpan = [{ fromMs: start, toMs: start + 4 * HOUR_MS }];
    const halfSpan = [{ fromMs: start, toMs: start + 2 * HOUR_MS }];

    // voll: 70 * (0.5 + 0.5 * 1) = 70
    // halbA / halbB: 80 * (0.5 + 0.5 * 0.5) = 60 (Gleichstand)
    // unsicher: 100 * 1 = 100, aber certain = false -> bleibt hinter allen sicheren
    const targets = [
      makeTarget("unsicher", { certain: false, total: 100, newSpans: fullSpan }),
      // Bei sicherem Ziel zählt nur sure, nicht die zusätzliche Zeit in new.
      makeTarget("halbA", { certain: true, total: 80, sureSpans: halfSpan, newSpans: fullSpan }),
      makeTarget("halbB", { certain: true, total: 80, sureSpans: halfSpan }),
      makeTarget("voll", { certain: true, total: 70, sureSpans: fullSpan }),
    ];

    const result = clearTargets(targets, clear);
    expect(result.map((entry) => entry.target.object.id)).toEqual(["voll", "halbA", "halbB", "unsicher"]);
    expect(result.map((entry) => entry.clearMs)).toEqual([
      4 * HOUR_MS,
      2 * HOUR_MS,
      2 * HOUR_MS,
      4 * HOUR_MS,
    ]);
  });
});

describe("Wolkenzellen und Nachtzustand", () => {
  it("kombiniert Ensemble-Chancen und Bewölkung ohne Doppelte und lässt Lücken weg", () => {
    const t0 = local(2026, 12, 19, 18, 0);
    const t1 = t0 + HOUR_MS;
    const t2 = t0 + 2 * HOUR_MS;
    const t3 = t0 + 3 * HOUR_MS;
    const t4 = t0 + 4 * HOUR_MS;

    const hours: WeatherHour[] = [
      weatherHour(t2, 60),
      weatherHour(t0, 90),
      weatherHour(t1, null),
      weatherHour(t3, null),
      weatherHour(t2, 10),
    ];
    const chances: ChanceHour[] = [
      { unixMs: t4, chance: 1 },
      { unixMs: t0, chance: 0.75 },
      { unixMs: t1, chance: 0.25 },
      { unixMs: t0, chance: 0.1 },
    ];

    // t0: 1 - 0.75 (Chance schlägt clouds und doppelten Eintrag), t1: 1 - 0.25 trotz clouds null,
    // t2: 60 / 100, t3: fehlt ganz, t4: 1 - 1 nur aus chances.
    expect(chanceCells(hours, chances)).toEqual([
      { unixMs: t0, cloudy: 0.25 },
      { unixMs: t1, cloudy: 0.75 },
      { unixMs: t2, cloudy: 0.6 },
      { unixMs: t4, cloudy: 0 },
    ]);
    expect(chanceCells([], [])).toEqual([]);
  });

  it("bestimmt den Zustand einer Nacht aus Fenstern und mittlerer Bewölkung", () => {
    const one: ClearSpan[] = [{ fromMs: 0, toMs: HOUR_MS, chance: 0.8 }];
    expect(nightState(one, null)).toBe("clear");
    expect(nightState(one, { mean: 95 })).toBe("clear");
    expect(nightState(null, null)).toBe("unknown");
    expect(nightState(null, { mean: 10 })).toBe("unknown");
    expect(nightState([], null)).toBe("overcast");
    expect(nightState([], { mean: 80 })).toBe("overcast");
    expect(nightState([], { mean: 95 })).toBe("overcast");
    expect(nightState([], { mean: 79.9 })).toBe("mixed");
    expect(nightState([], { mean: 30 })).toBe("mixed");
  });
});
