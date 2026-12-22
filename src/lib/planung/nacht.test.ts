import { describe, expect, it } from "vitest";
import {
  clipSpans,
  highestIn,
  altitudeAt,
  areaPath,
  cloudText,
  clock,
  curvePath,
  directionName,
  effective,
  HOUR_MS,
  hourTicks,
  isoDate,
  monthRange,
  moonText,
  nightSubtitle,
  nightTitle,
  remembered,
  shiftNight,
  skyStops,
  spanPath,
  spansText,
  timeX,
  usable,
} from "./nacht";
import type { CurveGrid, PlanNight, TargetNight, WeatherHour } from "./types";

// Ortszeit des Rechners: Die Tests rechnen deshalb nur mit Zeitpunkten, die sie selbst in Ortszeit bilden.
const at = (text: string) => new Date(text).getTime();
const grid: CurveGrid = { fromMs: at("2026-12-19T16:30:00"), toMs: at("2026-12-20T08:00:00"), stepMs: 10 * 60_000 };

function night(changes: Partial<PlanNight> = {}): PlanNight {
  return {
    night: "2026-12-19",
    kind: "dark",
    fromMs: at("2026-12-19T18:19:00"),
    toMs: at("2026-12-20T06:16:00"),
    twilight: {
      sunset: grid.fromMs,
      civilDusk: at("2026-12-19T17:05:00"),
      nauticalDusk: at("2026-12-19T17:42:00"),
      astronomicalDusk: at("2026-12-19T18:19:00"),
      astronomicalDawn: at("2026-12-20T06:16:00"),
      nauticalDawn: at("2026-12-20T06:53:00"),
      civilDawn: at("2026-12-20T07:30:00"),
      sunrise: grid.toMs,
    },
    moonIllumination: 0.776,
    moonWaxing: true,
    moonUp: [],
    ...changes,
  };
}

describe("clipSpans und highestIn", () => {
  const curve = { fromMs: 0, toMs: 40, stepMs: 10 };
  const heights = [10, 30, 50, 40, 20];

  it("schneidet zwei Listen von Zeiträumen", () => {
    const spans = [{ fromMs: 0, toMs: 10 }, { fromMs: 20, toMs: 40 }];
    expect(clipSpans(spans, [{ fromMs: 5, toMs: 25 }, { fromMs: 30, toMs: 35 }])).toEqual([
      { fromMs: 5, toMs: 10 },
      { fromMs: 20, toMs: 25 },
      { fromMs: 30, toMs: 35 },
    ]);
    expect(clipSpans(spans, [{ fromMs: 10, toMs: 20 }])).toEqual([]);
  });

  it("nimmt nur den Stand innerhalb der Zeiträume", () => {
    expect(highestIn(heights, curve, [{ fromMs: 0, toMs: 40 }])).toBe(50);
    expect(highestIn(heights, curve, [{ fromMs: 25, toMs: 40 }])).toBe(45);
    expect(highestIn(heights, curve, [{ fromMs: 30, toMs: 40 }, { fromMs: 5, toMs: 10 }])).toBe(40);
    expect(highestIn(heights, curve, [])).toBeNull();
  });
});

describe("Zeitachse", () => {
  it("rundet Uhrzeiten auf Minuten", () => {
    expect(clock(at("2026-12-19T18:18:40"))).toBe("18:19");
    expect(clock(at("2026-12-19T23:59:45"))).toBe("00:00");
  });

  it("nennt nutzbare Zeit in Minuten oder Stunden", () => {
    expect(usable(45 * 60_000)).toBe("45 min");
    expect(usable(59.6 * 60_000)).toBe("1,0 h");
    expect(usable(11 * HOUR_MS)).toBe("11,0 h");
    expect(usable(0)).toBe("0 min");
  });

  it("setzt volle Stunden und beschriftet jede zweite", () => {
    const ticks = hourTicks(grid, 568);
    expect(ticks.map((tick) => new Date(tick.unixMs).getHours())).toEqual([17, 18, 19, 20, 21, 22, 23, 0, 1, 2, 3, 4, 5, 6, 7, 8]);
    expect(ticks.filter((tick) => tick.label).map((tick) => tick.label)).toEqual(["18", "20", "22", "0", "2", "4", "6"]);
    expect(hourTicks(grid, 200).filter((tick) => tick.label).map((tick) => tick.label)).toEqual(["20", "0", "4"]);
  });

  it("bleibt bei leerem Zeitraum endlich", () => {
    expect(timeX({ fromMs: 5, toMs: 5 }, 5, 100)).toBe(0);
  });

  it("färbt den Himmel von der Dämmerung in die Nacht, ohne echte Nacht nur bis zur Dämmerung", () => {
    const stops = skyStops(night(), grid);
    expect(stops).toHaveLength(8);
    expect(stops[0]?.offset).toBe(0);
    expect(stops.at(-1)?.offset).toBe(1);
    expect(stops.every((stop, index) => index === 0 || stop.offset >= (stops[index - 1]?.offset ?? 0))).toBe(true);
    const summer = night({ twilight: { ...night().twilight, astronomicalDusk: null, astronomicalDawn: null } });
    expect(skyStops(summer, grid)).toHaveLength(6);
  });
});

describe("Höhenkurven", () => {
  const small: CurveGrid = { fromMs: 0, toMs: 2_500, stepMs: 1_000 };
  const altitudes = [0, 45, 90, 45];

  it("verbindet die Punkte, der letzte liegt am Ende des Rasters", () => {
    expect(curvePath(altitudes, small, 250, 90)).toBe("M0,90L100,45L200,0L250,45");
    expect(curvePath([10], small, 250, 90)).toBe("");
    expect(curvePath([-20, 10], { fromMs: 0, toMs: 1_000, stepMs: 1_000 }, 100, 90)).toBe("M0,90L100,80");
  });

  it("findet Höhen zwischen den Punkten, auch im kürzeren letzten Abschnitt", () => {
    expect(altitudeAt(altitudes, small, 500)).toBeCloseTo(22.5);
    expect(altitudeAt(altitudes, small, 2_250)).toBeCloseTo(67.5);
    expect(altitudeAt(altitudes, small, 2_500)).toBeCloseTo(45);
    expect(altitudeAt(altitudes, small, 2_501)).toBeNull();
    expect(altitudeAt([], small, 0)).toBeNull();
  });

  it("füllt nur die nutzbaren Zeiträume, mit Punkten genau an den Rändern", () => {
    expect(areaPath(altitudes, [{ fromMs: 500, toMs: 1_500 }], small, 250, 90)).toBe("M50,90L50,67.5L100,45L150,22.5L150,90Z");
    expect(areaPath(altitudes, [{ fromMs: 0, toMs: 100 }, { fromMs: 2_400, toMs: 9_000 }], small, 250, 90).split("Z")).toHaveLength(3);
    expect(areaPath(altitudes, [], small, 250, 90)).toBe("");
    expect(areaPath(altitudes, [{ fromMs: 5_000, toMs: 6_000 }], small, 250, 90)).toBe("");
  });

  it("hebt dasselbe Stück als Linie hervor", () => {
    expect(spanPath(altitudes, [{ fromMs: 500, toMs: 1_500 }], small, 250, 90)).toBe("M50,67.5L100,45L150,22.5");
  });
});

describe("Sätze zur Nacht", () => {
  it("nennt die Nacht beim Namen", () => {
    expect(nightTitle("2026-12-19", "2026-12-19")).toBe("Heute Nacht");
    expect(nightTitle("2026-12-20", "2026-12-19")).toBe("Morgen Nacht");
    expect(nightTitle("2026-12-31", "2026-12-19")).toBe("Nacht zum 1. Januar");
    expect(nightSubtitle("2026-12-19")).toBe("Samstag auf Sonntag, 19./20. Dezember");
    expect(nightSubtitle("2026-12-31")).toBe("Donnerstag auf Freitag, 31. Dezember/1. Januar");
  });

  it("nennt eine vorgeschlagene Nacht Wochen später nicht Heute Nacht", () => {
    expect(nightTitle("2026-08-23", "2026-06-21")).toBe("Nacht zum 24. August");
    expect(nightTitle("2026-06-22", "2026-06-21")).toBe("Morgen Nacht");
    expect(nightTitle("2027-02-14", "2026-12-21")).toBe("Nacht zum 15. Februar");
  });

  it("blättert über Monats- und Jahresgrenzen und die Zeitumstellung", () => {
    expect(shiftNight("2026-12-31", 1)).toBe("2027-01-01");
    expect(shiftNight("2027-03-01", -1)).toBe("2027-02-28");
    expect(shiftNight("2026-10-24", 2)).toBe("2026-10-26");
    expect(isoDate(new Date(2026, 0, 5))).toBe("2026-01-05");
  });

  it("sagt, wann der Mond stört", () => {
    const { fromMs, toMs } = night();
    const up = (...spans: [number, number][]) => night({ moonUp: spans.map(([a, b]) => ({ fromMs: a, toMs: b })) });
    expect(moonText(night())).toBe("78 %, nicht am Himmel");
    expect(moonText(up([fromMs, at("2026-12-20T03:39:00")]))).toBe("78 %, bis 03:39");
    expect(moonText(up([at("2026-12-20T04:10:00"), toMs]))).toBe("78 %, ab 04:10");
    expect(moonText(up([fromMs, toMs]))).toBe("78 %, die ganze Nacht");
    expect(moonText(up([at("2026-12-19T20:00:00"), at("2026-12-20T01:00:00")]))).toBe("78 %, 20:00 bis 01:00");
    expect(moonText(up([fromMs, at("2026-12-19T19:00:00")], [at("2026-12-20T05:30:00"), toMs]))).toBe("78 %, bis 19:00 und ab 05:30");
  });

  it("fasst Zeiträume zusammen", () => {
    expect(spansText([{ fromMs: at("2026-12-19T18:19:00"), toMs: at("2026-12-20T05:14:00") }])).toBe("18:19 bis 05:14");
    expect(spansText([])).toBe("");
  });

  it("beschreibt die Wolken", () => {
    const hours = (values: (number | null)[], from = "2026-12-19T18:00:00"): WeatherHour[] =>
      values.map((clouds, index) => ({
        unixMs: at(from) + index * HOUR_MS,
        clouds,
        cloudsLow: null,
        cloudsMid: null,
        cloudsHigh: null,
        temperature: null,
        dewPoint: null,
        wind: null,
        rainProbability: null,
      }));
    const fill = (count: number, value: number) => Array.from({ length: count }, () => value);
    expect(cloudText(hours(fill(13, 5)), night())).toBe("klar");
    expect(cloudText(hours(fill(13, 95)), night())).toBe("bedeckt");
    expect(cloudText(hours(fill(13, 60)), night())).toBe("wechselnd bewölkt");
    expect(cloudText(hours([...fill(2, 90), ...fill(11, 10)]), night())).toBe("klar ab 20 Uhr");
    expect(cloudText(hours([...fill(4, 10), ...fill(9, 80)]), night())).toBe("klar bis 22 Uhr");
    expect(cloudText(hours([90, 10, 90, 90, 10, 10, 10, 90, 90, 90, 90, 90, 90]), night())).toBe("klar 22 bis 1 Uhr");
    expect(cloudText(hours([...fill(5, 5), null, ...fill(7, 5)]), night())).toBeNull();
    expect(cloudText(hours(fill(4, 5)), night())).toBeNull();
  });

  it("nennt die besten Monate, auch über den Jahreswechsel", () => {
    expect(monthRange([10, 11, 12])).toBe("Oktober bis Dezember");
    expect(monthRange([1, 2, 11, 12])).toBe("November bis Februar");
    expect(monthRange([6])).toBe("Juni");
    expect(monthRange([3, 10])).toBe("März und Oktober");
    expect(monthRange([])).toBe("");
    expect(monthRange([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12])).toBe("das ganze Jahr");
  });

  it("ordnet Azimute den acht Richtungen zu", () => {
    expect([0, 22.4, 22.5, 180, 247.4, 337.5, 359, -10, 725].map(directionName)).toEqual([
      "Norden", "Norden", "Nordosten", "Süden", "Südwesten", "Norden", "Norden", "Norden", "Norden",
    ]);
  });

  it("rechnet Randstunden nur mit, wenn sie ins Fenster reichen", () => {
    const at18 = at("2026-12-19T18:00:00");
    const row = (values: number[], from = at18): WeatherHour[] =>
      values.map((clouds, index) => ({
        unixMs: from + index * HOUR_MS, clouds, cloudsLow: null, cloudsMid: null, cloudsHigh: null, temperature: null, dewPoint: null, wind: null, rainProbability: null,
      }));
    const window = { fromMs: at("2026-12-19T18:50:00"), toMs: at("2026-12-20T05:50:00") };
    // Nur zehn Minuten der klaren ersten Stunde liegen im Fenster.
    expect(cloudText(row([5, ...Array.from({ length: 11 }, () => 95)]), window)).toBe("bedeckt");
    // Zwölf Stunden genügen der Zahl nach, decken das Ende aber nicht ab.
    expect(cloudText(row(Array.from({ length: 12 }, () => 5), at18 - HOUR_MS), window)).toBeNull();
  });

  const one = (altitude: number, from: number, to: number, changes: Partial<TargetNight> = {}): TargetNight => ({
    usableMs: to - from,
    spans: [{ fromMs: from, toMs: to }],
    best: { unixMs: from, altitude, azimuth: 0 },
    meanAltitude: altitude,
    moonSeparation: 90,
    moonUp: 0,
    ...changes,
  });
  const none: TargetNight = { usableMs: 0, spans: [], best: null, meanAltitude: null, moonSeparation: null, moonUp: 0 };

  it("zeigt bei sicheren Zielen nur die sichere Zeit", () => {
    const sure = one(40, 0, 4 * HOUR_MS);
    expect(effective({ sure, new: one(60, 4 * HOUR_MS, 8 * HOUR_MS), certain: true })).toBe(sure);
  });

  it("fasst bei unsicheren Zielen alles zum selben Stück der Nacht zusammen", () => {
    const result = effective({
      sure: one(40, 0, HOUR_MS / 3, { moonSeparation: 80, moonUp: 0 }),
      new: one(60, HOUR_MS / 3 + 4_000, 4 * HOUR_MS, { moonSeparation: 30, moonUp: 1 }),
      certain: false,
    });
    expect(result.spans).toEqual([{ fromMs: 0, toMs: 4 * HOUR_MS }]);
    expect(result.usableMs).toBe(4 * HOUR_MS - 4_000);
    expect(result.best?.altitude).toBe(60);
    expect(result.moonSeparation).toBe(30);
    expect(result.moonUp).toBeCloseTo(0.917, 2);
    expect(result.meanAltitude).toBeGreaterThan(58);
  });

  it("kommt mit nur einem Teil oder keinem zurecht", () => {
    const fresh = one(60, 0, HOUR_MS);
    expect(effective({ sure: none, new: fresh, certain: false })).toBe(fresh);
    expect(effective({ sure: none, new: none, certain: false })).toBe(none);
  });
});

describe("gemerkte Lage", () => {
  it("fragt jeden Zeitpunkt nur einmal und ändert am Pfad nichts", () => {
    let asked = 0;
    const place = (unixMs: number) => (asked++, ((unixMs - grid.fromMs) / 60_000) * 1.37 - 4);
    const altitudes = Array.from({ length: 94 }, (_, index) => 50 * Math.sin(index / 30));
    const spans = [{ fromMs: grid.fromMs + 1_234_567, toMs: grid.toMs - 7_654_321 }];
    const quick = remembered(place);
    const draw = (one: typeof place) => curvePath(altitudes, grid, 900, 45, one) + areaPath(altitudes, spans, grid, 900, 45, one);
    const expected = draw(place);
    asked = 0;
    expect(draw(quick)).toBe(expected);
    expect(draw(quick)).toBe(expected);
    // 94 Punkte des Rasters und die beiden Grenzen des Zeitraums
    expect(asked).toBe(96);
  });
});

describe("Nacht der Zeitumstellung", () => {
  it("Kurve und Leiste setzen dieselbe Uhrzeit an dieselbe Stelle", () => {
    // Die Uhr springt nach dem dritten Punkt um eine Stunde weiter, die Kurve muss den Sprung mitmachen.
    const curve = { fromMs: 0, toMs: 40, stepMs: 10 };
    const jump = (unixMs: number) => (unixMs <= 20 ? unixMs : unixMs + 10) * 2;
    expect(curvePath([0, 0, 0, 0, 0], curve, 100, 90, jump)).toBe("M0,90L20,90L40,90L80,90L100,90");
    expect(areaPath([90, 90, 90, 90, 90], [{ fromMs: 20, toMs: 40 }], curve, 100, 90, jump)).toBe("M40,90L40,0L80,0L100,0L100,90Z");
  });
});
