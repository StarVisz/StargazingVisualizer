// Zeichnen der Beschriftung auf ein Canvas: im Viewer (mit Ein- und Ausblenden) und beim Export (alles voll sichtbar).

import { ANCHORS, type Frame, type LabelItem, type Placement, type TextSize, toScreen } from "./engine";

export const GOLD = "210 174 109";
export const CREAM = "#ece6da";
export const FONT_PROMINENT = '500 22px "Source Serif 4 Variable", Georgia, serif';
export const FONT_NAME = '600 13px "Inter Variable", "Segoe UI", sans-serif';
export const FONT_DETAIL = '11px "JetBrains Mono Variable", Consolas, monospace';

/** Lädt die Schriften der Beschriftung, bevor gemessen oder gezeichnet wird. */
export async function loadLabelFonts(): Promise<void> {
  await Promise.all([FONT_PROMINENT, FONT_NAME, FONT_DETAIL].map((font) => document.fonts.load(font)));
}

let measureContext: CanvasRenderingContext2D | null = null;

/** Größe des Textblocks eines Namens in CSS-Pixeln. */
export function measureLabel(item: LabelItem, prominent: boolean): TextSize {
  measureContext ??= document.createElement("canvas").getContext("2d");
  const context = measureContext!;
  context.font = prominent ? FONT_PROMINENT : FONT_NAME;
  const name = context.measureText(item.name).width;
  context.font = FONT_DETAIL;
  const detail = context.measureText(item.detail).width;
  return { width: Math.ceil(Math.max(name, detail)), height: prominent ? 38 : 28 };
}

/** Umrisse, nur innerhalb des Bildes. `alpha` je Objekt zwischen 0 und 1. */
export function drawOutlines(
  context: CanvasRenderingContext2D,
  frame: Frame,
  outlines: Iterable<{ item: LabelItem; alpha: number }>,
): void {
  const [ix0, iy0] = toScreen(frame, 0, 0);
  const [ix1, iy1] = toScreen(frame, frame.imageWidth, frame.imageHeight);
  context.save();
  context.beginPath();
  context.rect(ix0, iy0, ix1 - ix0, iy1 - iy0);
  context.clip();
  context.lineWidth = 1.3;
  context.shadowColor = "rgb(0 0 0 / 80%)";
  context.shadowBlur = 3;
  const smallest = Math.min(frame.width, frame.height);
  for (const { item, alpha } of outlines) {
    const pixels = (item.size ?? 0) * frame.zoom;
    // Eine Ellipse, die größer als die Ansicht ist, sagt nichts mehr; echte Umrisse schon.
    if (!item.contour && (pixels < 8 || pixels > 0.6 * smallest)) continue;
    context.strokeStyle = `rgb(${GOLD} / ${(item.contour ? 0.55 : 0.5) * alpha})`;
    for (const shape of item.shapes) {
      context.beginPath();
      shape.forEach(([x, y], index) => {
        const [sx, sy] = toScreen(frame, x, y);
        if (index) context.lineTo(sx, sy);
        else context.moveTo(sx, sy);
      });
      context.stroke();
    }
  }
  context.restore();
}

/**
 * Markierungen, Führungslinien und Namen. `offset` ist der Textkasten relativ zur Markierung, so wie er beim
 * Platzieren lag (beim Export einfach `box - (sx, sy)`).
 */
export function drawPlacements(
  context: CanvasRenderingContext2D,
  frame: Frame,
  entries: Iterable<{ placement: Placement; offset: [number, number, number, number]; alpha: number }>,
): void {
  context.save();
  context.shadowColor = "rgb(0 0 0 / 90%)";
  context.shadowBlur = 4;
  context.lineWidth = 1.2;
  // Im Himmel stellt der Name eines Fotos davor etwas anderes ein.
  context.textBaseline = "alphabetic";
  for (const { placement, offset, alpha } of entries) {
    const { item, prominent } = placement;
    const [sx, sy] = toScreen(frame, item.x, item.y);
    const box: [number, number, number, number] = [sx + offset[0], sy + offset[1], sx + offset[2], sy + offset[3]];
    const radius = placement.radius;
    context.globalAlpha = alpha;
    context.strokeStyle = `rgb(${GOLD})`;
    context.setLineDash([]);
    if (item.star) {
      context.beginPath();
      context.arc(sx, sy, 8, 0, 2 * Math.PI);
      context.stroke();
    } else if (item.size === null) {
      context.setLineDash([3, 3]);
      context.globalAlpha = alpha * 0.75;
      context.beginPath();
      context.arc(sx, sy, 7, 0, 2 * Math.PI);
      context.stroke();
      context.setLineDash([]);
    } else if (!item.shapes.length || item.size * frame.zoom < 8) {
      context.beginPath();
      context.arc(sx, sy, 5, 0, 2 * Math.PI);
      context.stroke();
    }

    // Führungslinie vom Rand der Markierung zur Schrift
    const [dx, dy] = ANCHORS[placement.anchor] ?? [1, -1];
    const lx = dx > 0 ? box[0] - 4 : dx < 0 ? box[2] + 4 : (box[0] + box[2]) / 2;
    const ly = dy === 0 || dx !== 0 ? (box[1] + box[3]) / 2 : dy > 0 ? box[1] - 3 : box[3] + 3;
    const angle = Math.atan2(ly - sy, lx - sx);
    const start = item.star ? 8 : item.size === null ? 7 : Math.min(radius * 0.8, Math.hypot(lx - sx, ly - sy) - 4);
    context.globalAlpha = alpha * 0.8;
    context.beginPath();
    context.moveTo(sx + start * Math.cos(angle), sy + start * Math.sin(angle));
    context.lineTo(lx, ly);
    context.stroke();

    context.globalAlpha = alpha;
    context.textAlign = dx > 0 ? "left" : dx < 0 ? "right" : "center";
    const tx = dx > 0 ? box[0] : dx < 0 ? box[2] : (box[0] + box[2]) / 2;
    context.font = prominent ? FONT_PROMINENT : FONT_NAME;
    context.fillStyle = CREAM;
    context.fillText(item.name, tx, box[1] + (prominent ? 20 : 13));
    context.font = FONT_DETAIL;
    context.fillStyle = `rgb(${GOLD})`;
    context.fillText(item.detail, tx, box[1] + (prominent ? 36 : 27));
  }
  context.restore();
}
