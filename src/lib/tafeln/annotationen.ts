// Einzeichnungen auf der Bühne einer Tafel: Koordinatengitter, Namen und Umrisse, Kreise, Nummern, Kompass, Maßstab.

import { clipPath, compass, gridLines, gridSteps, type Rect, type ScaleBar, scaleBar } from "../himmelsraster";
import { drawOutlines, drawPlacements, measureLabel } from "../labels/draw";
import { ANCHORS, type Category, type Frame, placeLabels } from "../labels/engine";
import type { Prepared } from "../labels/prepare";
import { scaleArcsec, type Wcs } from "../sky/wcs";
import { insideRect, type Layout, type Stage, toPanel } from "./layout";
import { CREAM, GOLD, GOLD_SOFT, MONO, SANS } from "./stil";

export type Box = [number, number, number, number];

export type Density = "wenige" | "mittel" | "viele";
/** Lange Kante der gedachten Bildschirmfläche je Dichte: kleiner heißt größere Schrift und weniger Namen. */
const DENSITY: Record<Density, number> = { wenige: 800, mittel: 1100, viele: 1500 };

export interface Circle {
  id: string;
  /** Lage und große Achse in Bildpunkten */
  x: number;
  y: number;
  size: number | null;
  label: string;
}

export interface Annotations {
  /** Lösung in der Größe des geladenen Fotos, `null` ohne Koordinaten */
  wcs: Wcs | null;
  items: Prepared[];
  circles: Circle[];
  names: boolean;
  density: Density;
  outlines: boolean;
  hidden: Category[];
  /** Vergrößert die Schrift der Namen, z. B. fürs Handy. Ohne Angabe 1 */
  emphasis?: number;
  /** Nummerierte Objekte (Übersicht), in der Reihenfolge ihrer Nummern */
  numbered: Prepared[];
  grid: boolean;
  compass: boolean;
  scale: boolean;
}

const boxOf = (rect: Rect): Box => [rect.x, rect.y, rect.x + rect.width, rect.y + rect.height];
const hits = (box: Box, others: Box[]) => others.some((other) => box[0] < other[2] && box[2] > other[0] && box[1] < other[3] && box[3] > other[1]);

/** Alles zwischen `outer` und `inner` als Streifen oben, unten, links und rechts. Leere Streifen fehlen. */
export function frameAround([left, top, right, bottom]: Box, [l, t, r, b]: Box): Box[] {
  const strips: Box[] = [
    [left, top, right, t],
    [left, b, right, bottom],
    [left, t, l, b],
    [r, t, right, b],
  ];
  return strips.filter(([x0, y0, x1, y1]) => x1 > x0 && y1 > y0);
}

/** Bildpunkt unter einem Tafelpunkt. */
function toImage(stage: Stage, px: number, py: number): [number, number] {
  return [
    stage.cx + (px - stage.rect.x - stage.rect.width / 2) / stage.scale,
    stage.cy + (py - stage.rect.y - stage.rect.height / 2) / stage.scale,
  ];
}

/** Kompass und Maßstab nebeneinander in einer Ecke der Bühne. */
export interface Tools {
  compass: [number, number] | null;
  scale: [number, number] | null;
  bar: ScaleBar | null;
  box: Box;
}

/**
 * Wählt die Ecke mit den wenigsten Objekten, außerhalb der Textflächen. Bei Gleichstand gilt die Reihenfolge
 * unten links, unten rechts, oben links, oben rechts.
 */
export function planTools(layout: Layout, stage: Stage, annotations: Annotations): Tools | null {
  const wcs = annotations.wcs;
  if (!wcs || (!annotations.compass && !annotations.scale)) return null;
  const bar = annotations.scale ? scaleBar(scaleArcsec(wcs) / stage.scale, 150, 230) : null;
  const lead = annotations.compass ? 112 : 24;
  const width = lead + (bar ? bar.pixels + 30 : 0);
  const height = 124;
  const r = layout.safe ?? stage.rect;
  const blocked = layout.blocked.map(boxOf);
  const weights = [
    ...annotations.items
      .filter((item) => !annotations.hidden.includes(item.category))
      .map((item) => ({ point: toPanel(stage, item.x, item.y), weight: Math.max(0.2, item.base / 100) })),
    ...annotations.circles.map((circle) => ({ point: toPanel(stage, circle.x, circle.y), weight: 5 })),
    ...annotations.numbered.map((item) => ({ point: toPanel(stage, item.x, item.y), weight: 5 })),
  ];
  let best: { box: Box; left: boolean; score: number } | null = null;
  for (const [x, y, left] of [
    [r.x, r.y + r.height - height, true],
    [r.x + r.width - width, r.y + r.height - height, false],
    [r.x, r.y, true],
    [r.x + r.width - width, r.y, false],
  ] as const) {
    const box: Box = [x, y, x + width, y + height];
    if (hits(box, blocked)) continue;
    const score = weights.reduce(
      (sum, { point: [px, py], weight }) => sum + (px >= box[0] && px <= box[2] && py >= box[1] && py <= box[3] ? weight : 0),
      0,
    );
    if (!best || score < best.score) best = { box, left, score };
  }
  if (!best) return null;
  const [x0, y0, x1] = best.box;
  const middle = y0 + height / 2;
  const compassAt: [number, number] | null = annotations.compass ? [best.left ? x0 + 56 : x1 - 56, middle + 8] : null;
  const scaleAt: [number, number] | null = bar ? [best.left ? x0 + lead : x1 - lead - bar.pixels, middle + 20] : null;
  return { compass: compassAt, scale: scaleAt, bar, box: best.box };
}

/** Gitter mit Werten am Rand. Kommt vor den Verlauf der Vorlage, damit es unter dem Text verblasst. */
export function drawGrid(
  context: CanvasRenderingContext2D,
  stage: Stage,
  wcs: Wcs,
  blocked: Rect[],
  tools: Tools | null,
  /** Die Werte stehen am Rand dieser Fläche, die Linien laufen über die ganze Bühne. */
  safe: Rect = stage.rect,
): void {
  const visible = Math.max(stage.rect.width / stage.scale / wcs.width, stage.rect.height / stage.scale / wcs.height);
  const step = gridSteps(wcs, Math.min(16, Math.max(3, Math.round(4 / Math.min(1, visible)))));
  const rect = stage.rect;
  const right = rect.x + rect.width;
  const bottom = rect.y + rect.height;
  const near = (a: number, b: number) => Math.abs(a - b) < 1.5;
  const labels: { text: string; x: number; y: number; edge: "left" | "right" | "top" | "bottom" }[] = [];

  context.save();
  context.beginPath();
  context.rect(rect.x, rect.y, rect.width, rect.height);
  context.clip();
  context.strokeStyle = "rgb(236 230 218 / 20%)";
  context.lineWidth = 1;
  for (const line of gridLines(wcs, step)) {
    const ends: [number, number][] = [];
    for (const path of line.paths) {
      for (const piece of clipPath(path.map(([x, y]) => toPanel(stage, x, y)), rect)) {
        if (piece.length < 2) continue;
        context.beginPath();
        piece.forEach(([x, y], index) => (index ? context.lineTo(x, y) : context.moveTo(x, y)));
        context.stroke();
        ends.push(piece[0]!, piece[piece.length - 1]!);
      }
    }
    // Dec-Werte links (sonst rechts), RA-Werte unten (sonst oben), wie auf Sternkarten.
    const order: ["left" | "right" | "top" | "bottom", (point: [number, number]) => boolean][] =
      line.kind === "dec"
        ? [["left", ([x]) => near(x, rect.x)], ["right", ([x]) => near(x, right)]]
        : [["bottom", ([, y]) => near(y, bottom)], ["top", ([, y]) => near(y, rect.y)]];
    for (const [edge, test] of order) {
      const point = ends.find(test);
      if (point) {
        labels.push({ text: line.label, x: point[0], y: point[1], edge });
        break;
      }
    }
  }

  context.font = `500 13px ${MONO}`;
  context.fillStyle = "rgb(236 230 218 / 78%)";
  context.shadowColor = "rgb(0 0 0 / 90%)";
  context.shadowBlur = 4;
  const placed: Box[] = [...blocked.map(boxOf), ...(tools ? [tools.box] : [])];
  for (const label of labels) {
    const width = context.measureText(label.text).width;
    const [safeRight, safeBottom] = [safe.x + safe.width, safe.y + safe.height];
    const x =
      label.edge === "left"
        ? safe.x + 6
        : label.edge === "right"
          ? safeRight - width - 6
          : Math.max(safe.x + 4, Math.min(safeRight - width - 4, label.x + 5));
    const y = label.edge === "top" ? safe.y + 18 : label.edge === "bottom" ? safeBottom - 8 : label.y - 5;
    const box: Box = [x - 4, y - 14, x + width + 4, y + 4];
    if (hits(box, placed) || box[1] < safe.y || box[3] > safeBottom) continue;
    placed.push([box[0] - 20, box[1] - 10, box[2] + 20, box[3] + 10]);
    context.textAlign = "left";
    context.fillText(label.text, x, y);
  }
  context.restore();
}

/**
 * Namen und Umrisse wie im Viewer. `k` sind Tafelpixel je Punkt der gedachten Bildschirmfläche (größer heißt größere
 * Schrift und weniger Namen), `free` bleibt frei und bekommt die Kästen der Namen dazu. Liefert die Kennungen der
 * Objekte, die einen Namen oder Umriss bekommen haben, und die Zahl der Namen.
 */
export function drawNames(
  context: CanvasRenderingContext2D,
  stage: Stage,
  annotations: Pick<Annotations, "items" | "circles" | "names" | "outlines" | "hidden">,
  wcs: Wcs,
  free: Box[],
  k: number,
): { shown: string[]; names: number } {
  const rect = stage.rect;
  const [left, top] = toImage(stage, rect.x, rect.y);
  const frame: Frame = {
    zoom: stage.scale / k,
    x: left,
    y: top,
    width: rect.width / k,
    height: rect.height / k,
    imageWidth: wcs.width,
    imageHeight: wcs.height,
    degPerPixel: scaleArcsec(wcs) / 3600,
  };
  const blocked = free.map(([l, t, r, b]): Box => [(l - rect.x) / k, (t - rect.y) / k, (r - rect.x) / k, (b - rect.y) / k]);
  const circled = new Set(annotations.circles.map((circle) => circle.id));
  const candidates = annotations.items.filter((item) => !circled.has(item.id));
  const { placements: all, outlined } = placeLabels(candidates, frame, new Map(), new Set(annotations.hidden), measureLabel, blocked);
  const placements = annotations.names ? all : [];
  const placed = new Set(placements.map((placement) => placement.item.id));
  const shown = new Set(placed);
  context.save();
  context.translate(rect.x, rect.y);
  context.scale(k, k);
  if (annotations.outlines) {
    // Echte Umrisse für alles, was wichtig genug ist; Ellipsen nur zu einem gezeigten Namen, sonst wird es unruhig.
    const outlinedItems = annotations.items.filter(
      (item) => item.shapes.length && (item.contour ? outlined.has(item.id) : placed.has(item.id)),
    );
    drawOutlines(context, frame, outlinedItems.map((item) => ({ item, alpha: 1 })));
    // Ein Umriss, der ganz außerhalb des Ausschnitts liegt, ist nicht zu sehen.
    const seen = ([x, y]: readonly [number, number]) => {
      const [px, py] = toPanel(stage, x, y);
      return px >= rect.x && py >= rect.y && px <= rect.x + rect.width && py <= rect.y + rect.height;
    };
    for (const item of outlinedItems) if (item.shapes.some((shape) => shape.some(seen))) shown.add(item.id);
  }
  drawPlacements(
    context,
    frame,
    placements.map((placement) => ({
      placement,
      offset: [
        placement.box[0] - placement.sx,
        placement.box[1] - placement.sy,
        placement.box[2] - placement.sx,
        placement.box[3] - placement.sy,
      ] as Box,
      alpha: 1,
    })),
  );
  context.restore();
  for (const placement of placements) {
    const [l, t, r, b] = placement.box;
    free.push([rect.x + l * k, rect.y + t * k, rect.x + r * k, rect.y + b * k]);
  }
  return { shown: [...shown], names: placements.length };
}

/** Goldene Kreise mit Führungslinie und Namen wie auf der 16:9-Vorlage; die Linie weicht Text und Rand aus. */
function drawCircles(context: CanvasRenderingContext2D, stage: Stage, circles: Circle[], free: Box[], safe: Rect): string[] {
  const drawn: string[] = [];
  context.save();
  context.strokeStyle = GOLD_SOFT;
  context.fillStyle = GOLD;
  context.lineWidth = 1.6;
  context.font = `600 17px ${SANS}`;
  context.shadowColor = "rgb(0 0 0 / 70%)";
  context.shadowBlur = 4;
  const limit = boxOf(safe);
  for (const circle of circles) {
    const [x, y] = toPanel(stage, circle.x, circle.y);
    // Der Kreis wird lieber kleiner, als am Textfeld abgeschnitten zu werden.
    const room = Math.min(...free.map(([l, t, r, b]) => Math.hypot(Math.max(l - x, 0, x - r), Math.max(t - y, 0, y - b)))) - 8;
    const radius = Math.min(160, Math.max(28, ((circle.size ?? 0) * stage.scale) / 2), room);
    const own: Box = [x - radius, y - radius, x + radius, y + radius];
    if (radius < 18 || !insideRect(own, safe)) continue;
    const width = context.measureText(circle.label).width;
    let chosen: { sx: number; sy: number; ex: number; ey: number; box: Box } | null = null;
    for (const [dx, dy] of [[1, -1], [-1, -1], [1, 1], [-1, 1]] as const) {
      const sx = x + dx * radius * Math.SQRT1_2;
      const sy = y + dy * radius * Math.SQRT1_2;
      const ex = sx + dx * 70;
      const ey = sy + dy * 40;
      const tx = dx > 0 ? ex + 4 : ex - 4 - width;
      const box: Box = dy < 0 ? [tx - 2, ey - 24, tx + width + 2, ey + 2] : [tx - 2, ey - 2, tx + width + 2, ey + 24];
      const fits = box[0] >= limit[0] && box[1] >= limit[1] && box[2] <= limit[2] && box[3] <= limit[3];
      if (fits && !hits(box, free)) {
        chosen = { sx, sy, ex, ey, box };
        break;
      }
      chosen ??= { sx, sy, ex, ey, box };
    }
    if (!chosen) continue;
    context.beginPath();
    context.arc(x, y, radius, 0, 2 * Math.PI);
    context.stroke();
    context.beginPath();
    context.moveTo(chosen.sx, chosen.sy);
    context.lineTo(chosen.ex, chosen.ey);
    context.stroke();
    context.textAlign = "left";
    context.fillText(circle.label, chosen.box[0] + 2, chosen.box[1] + 19);
    free.push(chosen.box, own);
    drawn.push(circle.id);
  }
  context.restore();
  return drawn;
}

/** Nummern an den Objekten der Übersicht: Umriss oder kleiner Kreis, Nummer in einem dunklen Schild daneben. */
function drawNumbers(context: CanvasRenderingContext2D, stage: Stage, numbered: Prepared[], free: Box[]): void {
  context.save();
  context.font = `600 15px ${SANS}`;
  const limit = boxOf(stage.rect);
  const markers = numbered.map((item) => {
    const [x, y] = toPanel(stage, item.x, item.y);
    const radius = item.star ? 7 : Math.min(260, Math.max(6, ((item.size ?? 0) * stage.scale) / 2));
    return { item, x, y, radius };
  });
  // Erst alle Markierungen belegen, damit keine Nummer auf einem anderen Objekt landet.
  const taken: Box[] = [...free, ...markers.map(({ x, y }): Box => [x - 6, y - 6, x + 6, y + 6])];

  context.lineWidth = 1.4;
  context.shadowColor = "rgb(0 0 0 / 80%)";
  context.shadowBlur = 3;
  for (const { item, x, y, radius } of markers) {
    context.strokeStyle = "rgb(210 174 109 / 70%)";
    const huge = !item.contour && 2 * radius > 0.35 * Math.min(stage.rect.width, stage.rect.height);
    const outline = !item.star && item.shapes.length > 0 && radius > 12 && !huge;
    if (outline) {
      for (const shape of item.shapes) {
        context.beginPath();
        shape.forEach(([sx, sy], index) => {
          const [px, py] = toPanel(stage, sx, sy);
          if (index) context.lineTo(px, py);
          else context.moveTo(px, py);
        });
        context.stroke();
      }
    } else {
      context.beginPath();
      context.arc(x, y, item.star ? 7 : 6, 0, 2 * Math.PI);
      context.stroke();
    }
  }

  context.shadowBlur = 0;
  markers.forEach(({ x, y, radius }, index) => {
    const text = String(index + 1);
    const width = context.measureText(text).width + 12;
    const height = 22;
    const reach = Math.min(radius, 60) * 0.72 + 8;
    let chosen: Box | null = null;
    for (const [dx, dy] of ANCHORS) {
      const ax = x + dx * reach;
      const ay = y + dy * reach;
      const left = dx > 0 ? ax : dx < 0 ? ax - width : ax - width / 2;
      const top = dy > 0 ? ay : dy < 0 ? ay - height : ay - height / 2;
      const box: Box = [left, top, left + width, top + height];
      const fits = box[0] >= limit[0] && box[1] >= limit[1] && box[2] <= limit[2] && box[3] <= limit[3];
      if (fits && !hits(box, taken)) {
        chosen = box;
        break;
      }
      if (fits) chosen ??= box;
    }
    chosen ??= [x + 6, y - 6 - height, x + 6 + width, y - 6];
    taken.push(chosen);
    const [l, t, r, b] = chosen;
    context.fillStyle = "rgb(8 10 17 / 82%)";
    context.strokeStyle = "rgb(210 174 109 / 80%)";
    context.lineWidth = 1;
    context.beginPath();
    context.roundRect(l + 0.5, t + 0.5, r - l - 1, b - t - 1, 11);
    context.fill();
    context.stroke();
    context.fillStyle = CREAM;
    context.textAlign = "center";
    context.fillText(text, (l + r) / 2, t + 16);
  });
  context.restore();
}

/** Nordpfeil in Gold, Ostpfeil in Creme, wie auf Sternkarten. */
function drawCompass(context: CanvasRenderingContext2D, stage: Stage, wcs: Wcs, at: [number, number]): void {
  const [ix, iy] = toImage(stage, at[0], at[1]);
  const { north, east } = compass(wcs, ix, iy);
  const [cx, cy] = at;
  const arrow = (direction: [number, number], length: number, color: string, label: string) => {
    const ex = cx + direction[0] * length;
    const ey = cy + direction[1] * length;
    context.strokeStyle = color;
    context.fillStyle = color;
    context.beginPath();
    context.moveTo(cx, cy);
    context.lineTo(ex, ey);
    context.stroke();
    const angle = Math.atan2(direction[1], direction[0]);
    context.beginPath();
    context.moveTo(ex, ey);
    context.lineTo(ex - 9 * Math.cos(angle - 0.4), ey - 9 * Math.sin(angle - 0.4));
    context.lineTo(ex - 9 * Math.cos(angle + 0.4), ey - 9 * Math.sin(angle + 0.4));
    context.closePath();
    context.fill();
    context.textAlign = "center";
    context.fillText(label, cx + direction[0] * (length + 14), cy + direction[1] * (length + 14) + 5);
  };
  context.save();
  context.lineWidth = 1.6;
  context.font = `600 15px ${SANS}`;
  context.shadowColor = "rgb(0 0 0 / 85%)";
  context.shadowBlur = 4;
  arrow(north, 44, GOLD, "N");
  arrow(east, 32, "rgb(236 230 218 / 80%)", "O");
  context.restore();
}

function drawScale(context: CanvasRenderingContext2D, bar: ScaleBar, at: [number, number]): void {
  const [x, y] = at;
  context.save();
  context.strokeStyle = CREAM;
  context.fillStyle = CREAM;
  context.lineWidth = 1.6;
  context.shadowColor = "rgb(0 0 0 / 85%)";
  context.shadowBlur = 4;
  context.beginPath();
  context.moveTo(x, y - 6);
  context.lineTo(x, y + 6);
  context.moveTo(x, y);
  context.lineTo(x + bar.pixels, y);
  context.moveTo(x + bar.pixels, y - 6);
  context.lineTo(x + bar.pixels, y + 6);
  context.stroke();
  context.font = `500 14px ${MONO}`;
  context.textAlign = "center";
  context.fillText(bar.label, x + bar.pixels / 2, y - 12);
  context.restore();
}

/**
 * Alles außer dem Gitter, in dieser Reihenfolge: Umrisse und Namen, Kreise, Nummern, Kompass, Maßstab. Zeichnet nur
 * auf der Bühne und nie in `layout.blocked`.
 */
export function drawAnnotations(
  context: CanvasRenderingContext2D,
  layout: Layout,
  stage: Stage,
  annotations: Annotations,
  tools: Tools | null,
): Prepared[] {
  const rect = stage.rect;
  const safe = layout.safe ?? rect;
  const free: Box[] = [...layout.blocked.map(boxOf), ...(tools ? [tools.box] : []), ...frameAround(boxOf(rect), boxOf(safe))];
  context.save();
  context.beginPath();
  context.rect(rect.x, rect.y, rect.width, rect.height);
  for (const blocked of layout.blocked) context.rect(blocked.x, blocked.y, blocked.width, blocked.height);
  context.clip("evenodd");
  const wcs = annotations.wcs;
  const named = wcs && (annotations.names || annotations.outlines) && !annotations.numbered.length;
  const k = (Math.max(rect.width, rect.height) / DENSITY[annotations.density]) * (annotations.emphasis ?? 1);
  const shown = new Set(named ? drawNames(context, stage, annotations, wcs, free, k).shown : []);
  for (const id of drawCircles(context, stage, annotations.circles, free, safe)) shown.add(id);
  if (annotations.numbered.length) drawNumbers(context, stage, annotations.numbered, free);
  if (wcs && tools?.compass) drawCompass(context, stage, wcs, tools.compass);
  if (tools?.bar && tools.scale) drawScale(context, tools.bar, tools.scale);
  context.restore();
  return annotations.numbered.length ? annotations.numbered : annotations.items.filter((item) => shown.has(item.id));
}
