// Zeichnen und Beschriften einer Nacht: Zeitachse, Höhenkurven, kurze Sätze. Alles ohne Zustand.

import type { CurveGrid, PlanNight, Span, TargetNight, WeatherHour } from "./types";

export const HOUR_MS = 3_600_000;
/** Höchste Höhe in den Kurven */
const TOP_DEG = 90;

/** `18:19`, gerundet auf Minuten, in Ortszeit des Rechners */
export const clock = (unixMs: number) =>
  new Date(Math.round(unixMs / 60_000) * 60_000).toLocaleTimeString("de-DE", { hour: "2-digit", minute: "2-digit" });

/** `11,0 h`, unter einer Stunde `45 min` */
export function usable(ms: number): string {
  const minutes = Math.round(ms / 60_000);
  return minutes < 60
    ? `${minutes} min`
    : `${(minutes / 60).toLocaleString("de-DE", { minimumFractionDigits: 1, maximumFractionDigits: 1 })} h`;
}

/** Waagrechte Lage eines Zeitpunkts in einer Grafik der Breite `width` */
export const timeX = (grid: Pick<CurveGrid, "fromMs" | "toMs">, unixMs: number, width: number) =>
  grid.toMs > grid.fromMs ? ((unixMs - grid.fromMs) / (grid.toMs - grid.fromMs)) * width : 0;

/** Volle Stunden in Ortszeit. Beschriftet wird jede zweite, bei wenig Platz jede vierte. */
export function hourTicks(
  grid: Pick<CurveGrid, "fromMs" | "toMs">,
  width: number,
): { unixMs: number; x: number; label: string | null }[] {
  const first = new Date(grid.fromMs);
  first.setMinutes(0, 0, 0);
  const ticks: { unixMs: number; x: number; label: string | null }[] = [];
  const perHour = timeX(grid, grid.fromMs + HOUR_MS, width);
  const every = perHour * 2 >= 34 ? 2 : 4;
  for (let unixMs = first.getTime(); unixMs <= grid.toMs; unixMs += HOUR_MS) {
    if (unixMs < grid.fromMs) continue;
    const hour = new Date(unixMs).getHours();
    const x = timeX(grid, unixMs, width);
    // Am Rand würde die Zahl abgeschnitten.
    ticks.push({ unixMs, x, label: hour % every === 0 && x > 8 && x < width - 8 ? String(hour) : null });
  }
  return ticks;
}

const pointMs = (grid: CurveGrid, index: number, count: number) =>
  index === count - 1 ? grid.toMs : grid.fromMs + index * grid.stepMs;

const altitudeY = (altitude: number, height: number) =>
  height - (Math.min(TOP_DEG, Math.max(0, altitude)) / TOP_DEG) * height;

const round = (value: number) => Math.round(value * 10) / 10;

/** Höhe zu einem Zeitpunkt, geradlinig zwischen den Punkten des Rasters */
export function altitudeAt(altitudes: readonly number[], grid: CurveGrid, unixMs: number): number | null {
  const count = altitudes.length;
  if (count < 2 || unixMs < grid.fromMs || unixMs > grid.toMs) return null;
  const index = Math.min(count - 2, Math.max(0, Math.floor((unixMs - grid.fromMs) / grid.stepMs)));
  const [from, to] = [pointMs(grid, index, count), pointMs(grid, index + 1, count)];
  const [a, b] = [altitudes[index] ?? 0, altitudes[index + 1] ?? 0];
  return to > from ? a + ((b - a) * (unixMs - from)) / (to - from) : a;
}

/** Waagrechte Lage eines Zeitpunkts. Ohne eigene Angabe gleichmäßig über das Raster. */
export type PlaceX = (unixMs: number) => number;

/**
 * Merkt sich die Lage jedes Zeitpunkts. Alle Kurven einer Nacht teilen ein Zeitraster, und die Uhrzeit dazu geht jedes
 * Mal durch den Kalender: Bei 280 Zielen kostete das ohne Gedächtnis über 100 ms.
 */
export function remembered(place: PlaceX): PlaceX {
  const known = new Map<number, number>();
  return (unixMs) => {
    let x = known.get(unixMs);
    if (x === undefined) known.set(unixMs, (x = place(unixMs)));
    return x;
  };
}

/** SVG-Pfad der Höhenkurve. Unter dem Horizont läuft sie auf der Grundlinie. */
export function curvePath(
  altitudes: readonly number[],
  grid: CurveGrid,
  width: number,
  height: number,
  place: PlaceX = (unixMs) => timeX(grid, unixMs, width),
): string {
  if (altitudes.length < 2) return "";
  return altitudes
    .map((altitude, index) => {
      const x = place(pointMs(grid, index, altitudes.length));
      return `${index ? "L" : "M"}${round(x)},${round(altitudeY(altitude, height))}`;
    })
    .join("");
}

/** SVG-Pfad der Fläche unter der Kurve, nur in den Zeiträumen `spans` */
export function areaPath(
  altitudes: readonly number[],
  spans: readonly Span[],
  grid: CurveGrid,
  width: number,
  height: number,
  place: PlaceX = (unixMs) => timeX(grid, unixMs, width),
): string {
  let path = "";
  for (const span of spans) {
    const points: string[] = [];
    const add = (unixMs: number) => {
      const altitude = altitudeAt(altitudes, grid, unixMs);
      if (altitude !== null) points.push(`${round(place(unixMs))},${round(altitudeY(altitude, height))}`);
    };
    const [from, to] = [Math.max(span.fromMs, grid.fromMs), Math.min(span.toMs, grid.toMs)];
    if (from >= to) continue;
    add(from);
    for (let index = 0; index < altitudes.length; index++) {
      const unixMs = pointMs(grid, index, altitudes.length);
      if (unixMs > from && unixMs < to) add(unixMs);
    }
    add(to);
    if (points.length < 2) continue;
    path += `M${round(place(from))},${height}L${points.join("L")}L${round(place(to))},${height}Z`;
  }
  return path;
}

/** Gemeinsame Zeiträume zweier aufsteigender Listen */
export function clipSpans(a: readonly Span[], b: readonly Span[]): Span[] {
  return a.flatMap((one) =>
    b
      .map((other) => ({ fromMs: Math.max(one.fromMs, other.fromMs), toMs: Math.min(one.toMs, other.toMs) }))
      .filter((span) => span.toMs > span.fromMs),
  );
}

/** Höchster Stand innerhalb der Zeiträume, `null` ohne gemeinsame Zeit mit der Kurve */
export function highestIn(altitudes: readonly number[], grid: CurveGrid, spans: readonly Span[]): number | null {
  let best: number | null = null;
  const take = (altitude: number | null) => {
    if (altitude !== null && (best === null || altitude > best)) best = altitude;
  };
  for (const span of spans) {
    take(altitudeAt(altitudes, grid, Math.max(span.fromMs, grid.fromMs)));
    take(altitudeAt(altitudes, grid, Math.min(span.toMs, grid.toMs)));
    altitudes.forEach((altitude, index) => {
      const unixMs = pointMs(grid, index, altitudes.length);
      if (unixMs > span.fromMs && unixMs < span.toMs) take(altitude);
    });
  }
  return best;
}

/** Nur das Kurvenstück in den Zeiträumen, zum Hervorheben */
export function spanPath(
  altitudes: readonly number[],
  spans: readonly Span[],
  grid: CurveGrid,
  width: number,
  height: number,
): string {
  return areaPath(altitudes, spans, grid, width, height)
    .split("Z")
    .filter(Boolean)
    .map((part) => `M${part.slice(part.indexOf("L") + 1, part.lastIndexOf("L"))}`)
    .join("");
}

const SKY = { day: "#2a3448", civil: "#1a2233", nautical: "#111725", dark: "#05070c" };

/** Farbverlauf des Himmels über die Nacht, Stellen von 0 bis 1 */
export function skyStops(
  night: PlanNight,
  grid: Pick<CurveGrid, "fromMs" | "toMs">,
  place: PlaceX = (unixMs) => timeX(grid, unixMs, 1),
): { offset: number; color: string }[] {
  const { twilight } = night;
  const marks: [number | null, string][] = [
    [grid.fromMs, SKY.day],
    [twilight.civilDusk, SKY.civil],
    [twilight.nauticalDusk, SKY.nautical],
    [twilight.astronomicalDusk, SKY.dark],
    [twilight.astronomicalDawn, SKY.dark],
    [twilight.nauticalDawn, SKY.nautical],
    [twilight.civilDawn, SKY.civil],
    [grid.toMs, SKY.day],
  ];
  return marks
    .filter((mark): mark is [number, string] => mark[0] !== null)
    .map(([unixMs, color]) => ({ offset: Math.min(1, Math.max(0, place(unixMs))), color }));
}

const asNoon = (night: string) => new Date(`${night}T12:00:00`);

function nextDay(date: Date): Date {
  const next = new Date(date);
  next.setDate(next.getDate() + 1);
  return next;
}

/** `Samstag auf Sonntag, 19./20. Dezember` */
export function nightSubtitle(night: string): string {
  const evening = asNoon(night);
  const morning = nextDay(evening);
  const weekday = (date: Date) => date.toLocaleDateString("de-DE", { weekday: "long" });
  const month = (date: Date) => date.toLocaleDateString("de-DE", { month: "long" });
  const first = month(evening) === month(morning) ? `${evening.getDate()}.` : `${evening.getDate()}. ${month(evening)}`;
  return `${weekday(evening)} auf ${weekday(morning)}, ${first}/${morning.getDate()}. ${month(morning)}`;
}

/** `Heute Nacht`, `Morgen Nacht`, sonst `Nacht zum 24. Dezember`. `tonight` ist die laufende oder nächste Nacht. */
export function nightTitle(night: string, tonight: string): string {
  if (night === tonight) return "Heute Nacht";
  if (night === isoDate(nextDay(asNoon(tonight)))) return "Morgen Nacht";
  return `Nacht zum ${nextDay(asNoon(night)).toLocaleDateString("de-DE", { day: "numeric", month: "long" })}`;
}

/** `2026-12-19` in Ortszeit */
export const isoDate = (date: Date) =>
  `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;

/** Nacht `days` Tage später (oder früher) */
export function shiftNight(night: string, days: number): string {
  const date = asNoon(night);
  date.setDate(date.getDate() + days);
  return isoDate(date);
}

/** Wann der Mond im dunklen Fenster stört: `78 %, bis 03:39`, `12 %, ab 04:10`, `5 %, nicht am Himmel` */
export function moonText(night: PlanNight): string {
  const share = `${Math.round(night.moonIllumination * 100)} %`;
  const [first, second] = night.moonUp;
  if (!first) return `${share}, nicht am Himmel`;
  // Eine Minute Spielraum: Die Grenzen sind gerechnet, nicht gerundet.
  const fromStart = first.fromMs <= night.fromMs + 60_000;
  const last = second ?? first;
  const toEnd = last.toMs >= night.toMs - 60_000;
  if (second) return `${share}, bis ${clock(first.toMs)} und ab ${clock(second.fromMs)}`;
  if (fromStart && toEnd) return `${share}, die ganze Nacht`;
  if (fromStart) return `${share}, bis ${clock(first.toMs)}`;
  if (toEnd) return `${share}, ab ${clock(first.fromMs)}`;
  return `${share}, ${clock(first.fromMs)} bis ${clock(first.toMs)}`;
}

/** Wie die Zeit heißt, in der geplant wird. Um die Sommersonnenwende wird es nicht ganz dunkel. */
export const darkWord = (night: Pick<PlanNight, "kind">) => (night.kind === "dark" ? "dunkel" : "Dämmerung");

/** `18:19 bis 05:14`, bei mehreren Zeiträumen mit Komma getrennt */
export const spansText = (spans: readonly Span[]) =>
  spans.map((span) => `${clock(span.fromMs)} bis ${clock(span.toMs)}`).join(", ");

/** Eine Stunde der Vorhersage in Worten, für den Tooltip */
export const weatherText = (hour: WeatherHour): string =>
  [
    `${new Date(hour.unixMs).getHours()} Uhr: ${Math.round(hour.clouds ?? 0)} % Wolken`,
    hour.cloudsLow !== null && hour.cloudsMid !== null && hour.cloudsHigh !== null
      ? `tief ${Math.round(hour.cloudsLow)} %, mittel ${Math.round(hour.cloudsMid)} %, hoch ${Math.round(hour.cloudsHigh)} %`
      : null,
    hour.temperature !== null ? `${Math.round(hour.temperature)} °C` : null,
    hour.wind !== null ? `Wind ${Math.round(hour.wind)} km/h` : null,
    hour.rainProbability ? `Regen ${Math.round(hour.rainProbability)} %` : null,
  ]
    .filter((part) => part !== null)
    .join("\n");

const CLEAR_PERCENT = 25;
/** Eine Randstunde zählt nur mit, wenn wenigstens so viel von ihr im Fenster liegt. */
const EDGE_MS = 20 * 60_000;

/**
 * Bewölkung im dunklen Fenster in wenigen Worten: `klar`, `bedeckt`, `klar ab 20 Uhr`, `klar 22 bis 2 Uhr`. `null`,
 * wenn die Vorhersage das Fenster nicht ganz abdeckt.
 */
export function cloudText(hours: readonly WeatherHour[], night: Pick<PlanNight, "fromMs" | "toMs">): string | null {
  const overlap = (hour: WeatherHour) => Math.min(hour.unixMs + HOUR_MS, night.toMs) - Math.max(hour.unixMs, night.fromMs);
  const touched = hours.filter((hour) => overlap(hour) > 0);
  const covered = touched.reduce((sum, hour) => sum + overlap(hour), 0);
  if (covered < night.toMs - night.fromMs - 60_000 || touched.some((hour) => hour.clouds === null)) return null;
  const inside = touched.filter((hour) => overlap(hour) >= EDGE_MS);
  const clear = inside.map((hour) => (hour.clouds ?? 100) <= CLEAR_PERCENT);
  const count = clear.filter(Boolean).length;
  if (!inside.length) return null;
  if (count === clear.length) return "klar";
  if (count === 0) return inside.every((hour) => (hour.clouds ?? 0) >= 80) ? "bedeckt" : "wechselnd bewölkt";
  // Längster klarer Abschnitt
  let best = { from: 0, length: 0 };
  let start = -1;
  clear.forEach((one, index) => {
    if (one && start < 0) start = index;
    if (one && index - start + 1 > best.length) best = { from: start, length: index - start + 1 };
    if (!one) start = -1;
  });
  const first = inside[best.from];
  if (!first) return null;
  const hour = (unixMs: number) => new Date(unixMs).getHours();
  const end = first.unixMs + best.length * HOUR_MS;
  if (best.from === 0) return `klar bis ${hour(end)} Uhr`;
  if (best.from + best.length === clear.length) return `klar ab ${hour(first.unixMs)} Uhr`;
  // Bei der Umstellung auf Winterzeit gibt es 2 Uhr zweimal.
  if (hour(first.unixMs) === hour(end)) return `kurz klar gegen ${hour(end)} Uhr`;
  return `klar ${hour(first.unixMs)} bis ${hour(end)} Uhr`;
}

const MONTHS = [
  "Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember",
];

/** `Oktober bis Dezember`, über den Jahreswechsel hinweg `November bis Februar`, einzeln `Juni`, sonst `März und Oktober` */
export function monthRange(best: readonly number[]): string {
  const chosen = new Set(best);
  if (chosen.size === 0) return "";
  if (chosen.size === 12) return "das ganze Jahr";
  const name = (month: number) => MONTHS[(month + 11) % 12] ?? "";
  const before = (month: number) => ((month + 10) % 12) + 1;
  const after = (month: number) => (month % 12) + 1;
  const runs = [...chosen]
    .filter((month) => !chosen.has(before(month)))
    .sort((a, b) => a - b)
    .map((from) => {
      let to = from;
      while (chosen.has(after(to))) to = after(to);
      return from === to ? name(from) : `${name(from)} bis ${name(to)}`;
    });
  return runs.length < 2 ? (runs[0] ?? "") : `${runs.slice(0, -1).join(", ")} und ${runs.at(-1)}`;
}

/**
 * Was für ein Ziel gilt und angezeigt wird: bei sicheren Zielen nur die sichere Zeit, sonst sicher und neu zusammen. So
 * gehören Zeitraum, Dauer, Höhe und Mond immer zum selben Stück der Nacht.
 */
export function effective(target: { sure: TargetNight; new: TargetNight; certain: boolean }): TargetNight {
  const { sure, new: fresh } = target;
  if (target.certain || fresh.usableMs === 0) return sure;
  if (sure.usableMs === 0) return fresh;
  const usableMs = sure.usableMs + fresh.usableMs;
  const spans: Span[] = [];
  for (const span of [...sure.spans, ...fresh.spans].toSorted((a, b) => a.fromMs - b.fromMs)) {
    const last = spans.at(-1);
    // Die Grenzen beider Teile sind auf Sekunden gerechnet, kleine Lücken dazwischen gibt es nicht wirklich.
    if (last && span.fromMs - last.toMs < 15_000) last.toMs = Math.max(last.toMs, span.toMs);
    else spans.push({ ...span });
  }
  const weighted = (a: number, b: number) => (a * sure.usableMs + b * fresh.usableMs) / usableMs;
  const higher = !sure.best || (fresh.best && fresh.best.altitude > sure.best.altitude) ? fresh.best : sure.best;
  return {
    usableMs,
    spans,
    best: higher,
    meanAltitude: sure.meanAltitude === null || fresh.meanAltitude === null ? (sure.meanAltitude ?? fresh.meanAltitude) : weighted(sure.meanAltitude, fresh.meanAltitude),
    moonSeparation: Math.min(sure.moonSeparation ?? 180, fresh.moonSeparation ?? 180),
    moonUp: weighted(sure.moonUp, fresh.moonUp),
  };
}

/** So viel Zeit mit Mond über dem Horizont, dass sein Abstand überhaupt zählt */
export const moonMatters = (night: TargetNight) => night.moonUp > 0.02;

const COMPASS = ["Norden", "Nordosten", "Osten", "Südosten", "Süden", "Südwesten", "Westen", "Nordwesten"];
export const DIRECTION_NAMES: readonly string[] = COMPASS;

/** Himmelsrichtung zu einem Azimut: `Südwesten` */
export const directionName = (azimuth: number) =>
  COMPASS[Math.floor((((azimuth % 360) + 360 + 22.5) % 360) / 45)] ?? "Norden";
