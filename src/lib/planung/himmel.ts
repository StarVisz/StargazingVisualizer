// Zeichnet Horizont, Sichtfenster und Bildausschnitt über die Himmelskugel. Läuft in der Bildschleife von Sky.svelte,
// deshalb ohne Zustand und mit wenig Punkten.

import { toSky, type HorizonFrame } from "./horizont";
import { DIRECTION_NAMES } from "./nacht";
import { outline, panels, positionAngle, type FieldOfView, type FramePlan } from "./rahmen";
import type { SeenSector } from "./types";
import type { Point, Sky } from "../sky/wcs";

export interface SkyCanvas {
  context: CanvasRenderingContext2D;
  /** Lage in Pixeln, `null` auf der abgewandten Himmelsseite */
  toScreen(ra: number, dec: number): Point | null;
  width: number;
  height: number;
}

const GOLD = "210, 174, 109";
const CREAM = "236, 230, 218";
const AZIMUTH_STEP = 6;
/** Feiner am Horizont, dort muss die Kante stimmen */
const GROUND_BANDS = [0, -3, -10, -25, -50, -90];

/** Rechteck aus Azimut und Höhe, als Teil einer Fläche */
export type SkyCell = [fromAzimuth: number, toAzimuth: number, fromAltitude: number, toAltitude: number];

/** Boden unter dem Horizont */
export function groundCells(): SkyCell[] {
  const cells: SkyCell[] = [];
  for (let band = 0; band + 1 < GROUND_BANDS.length; band++) {
    for (let azimuth = 0; azimuth < 360; azimuth += AZIMUTH_STEP) {
      cells.push([azimuth, azimuth + AZIMUTH_STEP, GROUND_BANDS[band + 1] ?? -90, GROUND_BANDS[band] ?? 0]);
    }
  }
  return cells;
}

/**
 * Himmel über dem Horizont, in den an diesem Standort noch nie fotografiert wurde (oder den ein Dach verdeckt).
 * `top` begrenzt nur mit Dach: Ohne Dach ist über jeder Aufnahme freier Himmel.
 */
export function unseenCells(sectors: readonly (SeenSector | null)[], roof: boolean): SkyCell[] {
  const cells: SkyCell[] = [];
  const add = (index: number, from: number, to: number) => {
    const size = 360 / sectors.length;
    // In Stücken von höchstens 15°, sonst schneiden gerade Kanten sichtbar ab.
    const parts = Math.max(1, Math.ceil((to - from) / 15));
    for (let part = 0; part < parts; part++) {
      cells.push([index * size, (index + 1) * size, from + ((to - from) * part) / parts, from + ((to - from) * (part + 1)) / parts]);
    }
  };
  sectors.forEach((sector, index) => {
    if (!sector) {
      add(index, 0, 90);
      return;
    }
    if (sector.low > 0) add(index, 0, sector.low);
    if (roof && sector.high < 90) add(index, sector.high, 90);
  });
  return cells;
}

/** Alle Zellen in einem Pfad, damit zwischen ihnen keine Nähte entstehen. Was halb hinter der Kugel liegt, entfällt. */
function traceCells(view: SkyCanvas, frame: HorizonFrame, cells: readonly SkyCell[]) {
  const { context } = view;
  // Nachbarn teilen sich Ecken.
  const known = new Map<string, Point | null>();
  const corner = (azimuth: number, altitude: number) => {
    const key = `${azimuth} ${altitude}`;
    let point = known.get(key);
    if (point === undefined) {
      point = view.toScreen(...toSky(frame, azimuth, altitude));
      known.set(key, point);
    }
    return point;
  };
  context.beginPath();
  for (const [a0, a1, h0, h1] of cells) {
    const points = [corner(a0, h0), corner(a1, h0), corner(a1, h1), corner(a0, h1)];
    const [p, q, r, s] = points;
    if (!p || !q || !r || !s) continue;
    context.moveTo(p[0], p[1]);
    context.lineTo(q[0], q[1]);
    context.lineTo(r[0], r[1]);
    context.lineTo(s[0], s[1]);
    context.closePath();
  }
}

function traceLine(view: SkyCanvas, points: readonly Sky[]) {
  let drawing = false;
  for (const [ra, dec] of points) {
    const point = view.toScreen(ra, dec);
    if (!point) {
      drawing = false;
      continue;
    }
    if (drawing) view.context.lineTo(point[0], point[1]);
    else view.context.moveTo(point[0], point[1]);
    drawing = true;
  }
}

const GROUND = groundCells();

/** Schmalere Streifen des Sichtfensters sagen am Himmel nichts und sehen wie ein Fehler aus. */
const MIN_HEIGHT_DEG = 6;

/** Boden, abgedunkelter unbekannter Himmel, Kanten des Sichtfensters und Himmelsrichtungen */
export function drawHorizon(view: SkyCanvas, frame: HorizonFrame, known: readonly (SeenSector | null)[], roof: boolean) {
  const { context } = view;
  const sectors = known.map((sector) => (sector && (roof ? sector.high : 90) - sector.low >= MIN_HEIGHT_DEG ? sector : null));
  if (sectors.some(Boolean)) {
    context.fillStyle = "rgba(8, 10, 17, 0.45)";
    traceCells(view, frame, unseenCells(sectors, roof));
    context.fill();
    context.strokeStyle = `rgba(${GOLD}, 0.55)`;
    context.lineWidth = 1.2;
    context.beginPath();
    const size = 360 / sectors.length;
    sectors.forEach((sector, index) => {
      if (!sector) return;
      const edge = (altitude: number) => [0, 0.5, 1].map((part) => toSky(frame, (index + part) * size, altitude));
      traceLine(view, edge(sector.low));
      if (roof && sector.high < 90) traceLine(view, edge(sector.high));
    });
    context.stroke();
  }

  context.fillStyle = "rgba(9, 9, 9, 0.93)";
  traceCells(view, frame, GROUND);
  context.fill();
  context.strokeStyle = `rgba(${GOLD}, 0.95)`;
  context.lineWidth = 1.8;
  context.beginPath();
  const line: Sky[] = [];
  for (let azimuth = 0; azimuth <= 360; azimuth += AZIMUTH_STEP / 2) line.push(toSky(frame, azimuth, 0));
  traceLine(view, line);
  context.stroke();

  context.textAlign = "center";
  context.textBaseline = "middle";
  DIRECTION_NAMES.forEach((name, index) => {
    const azimuth = index * 45;
    const point = view.toScreen(...toSky(frame, azimuth, 0));
    const below = view.toScreen(...toSky(frame, azimuth, -1));
    if (!point || !below) return;
    // Immer 22 Pixel unter der Linie, egal wie weit hineingezoomt ist
    const length = Math.hypot(below[0] - point[0], below[1] - point[1]) || 1;
    const [dx, dy] = [(below[0] - point[0]) / length, (below[1] - point[1]) / length];
    const main = index % 2 === 0;
    context.font = `500 ${main ? 16 : 13}px "Inter Variable", sans-serif`;
    context.fillStyle = `rgba(${CREAM}, ${main ? 0.95 : 0.7})`;
    context.fillText(name, point[0] + dx * 22, point[1] + dy * 22);
  });
  context.textAlign = "start";
}

/** Drehung der Ansicht in Grad, mit der der Zenit genau oben steht. Nah am Zenit `null`, dort kippte sie hin und her. */
export function levelAngle(center: Sky, frame: HorizonFrame): number | null {
  const zenith = toSky(frame, 0, 90);
  const dot =
    Math.sin(center[1] * (Math.PI / 180)) * Math.sin(zenith[1] * (Math.PI / 180)) +
    Math.cos(center[1] * (Math.PI / 180)) * Math.cos(zenith[1] * (Math.PI / 180)) * Math.cos((center[0] - zenith[0]) * (Math.PI / 180));
  if (Math.abs(dot) > Math.cos((4 * Math.PI) / 180)) return null;
  return positionAngle(center, zenith);
}

/** Griff zum Drehen: auf der Mittellinie, ein Stück über der Oberkante */
export function handlePoint(view: Pick<SkyCanvas, "toScreen">, plan: FramePlan, field: FieldOfView): { edge: Point; handle: Point } | null {
  const corners = outline(plan, field);
  const [left, right] = [view.toScreen(...corners[0]), view.toScreen(...corners[1])];
  const center = view.toScreen(...plan.center);
  if (!left || !right || !center) return null;
  const edge: Point = [(left[0] + right[0]) / 2, (left[1] + right[1]) / 2];
  const length = Math.hypot(edge[0] - center[0], edge[1] - center[1]) || 1;
  const reach = 34;
  return { edge, handle: [edge[0] + ((edge[0] - center[0]) / length) * reach, edge[1] + ((edge[1] - center[1]) / length) * reach] };
}

/** Felder des Ausschnitts mit Nummern, Mitte und Griff */
export function drawPlan(view: SkyCanvas, plan: FramePlan, field: FieldOfView, busy: boolean) {
  const { context } = view;
  const list = panels(plan, field);
  context.lineWidth = busy ? 2.2 : 1.7;
  context.strokeStyle = `rgba(${GOLD}, 1)`;
  context.fillStyle = `rgba(${GOLD}, 0.05)`;
  context.shadowColor = "rgba(0, 0, 0, 0.8)";
  list.forEach((panel, index) => {
    const points = panel.corners.map(([ra, dec]) => view.toScreen(ra, dec));
    const [a, b, c, d] = points;
    if (!a || !b || !c || !d) return;
    context.beginPath();
    context.moveTo(a[0], a[1]);
    context.lineTo(b[0], b[1]);
    context.lineTo(c[0], c[1]);
    context.lineTo(d[0], d[1]);
    context.closePath();
    context.fill();
    context.shadowBlur = 3;
    context.stroke();
    context.shadowBlur = 0;
    if (list.length < 2) return;
    // Nummer in die untere linke Ecke, ein Stück zur Mitte des Felds gerückt
    const middle: Point = [(a[0] + c[0]) / 2, (a[1] + c[1]) / 2];
    const inset = Math.min(0.5, 24 / (Math.hypot(middle[0] - d[0], middle[1] - d[1]) || 1));
    context.font = `400 19px "Source Serif 4 Variable", Georgia, serif`;
    context.textAlign = "center";
    context.textBaseline = "middle";
    context.save();
    context.fillStyle = `rgba(${GOLD}, 1)`;
    context.shadowBlur = 4;
    context.fillText(String(index + 1), d[0] + (middle[0] - d[0]) * inset, d[1] + (middle[1] - d[1]) * inset);
    context.restore();
    context.textAlign = "start";
  });
  const center = view.toScreen(...plan.center);
  if (center) {
    context.strokeStyle = `rgba(${CREAM}, 0.9)`;
    context.lineWidth = 1.5;
    context.beginPath();
    context.moveTo(center[0] - 8, center[1]);
    context.lineTo(center[0] + 8, center[1]);
    context.moveTo(center[0], center[1] - 8);
    context.lineTo(center[0], center[1] + 8);
    context.stroke();
  }
  const grip = handlePoint(view, plan, field);
  if (!grip) return;
  context.strokeStyle = `rgba(${GOLD}, 1)`;
  context.lineWidth = 1.5;
  context.beginPath();
  context.moveTo(...grip.edge);
  context.lineTo(...grip.handle);
  context.stroke();
  context.beginPath();
  context.arc(grip.handle[0], grip.handle[1], 8, 0, Math.PI * 2);
  context.fillStyle = "rgb(8, 10, 17)";
  context.fill();
  context.lineWidth = 2;
  context.stroke();
}
