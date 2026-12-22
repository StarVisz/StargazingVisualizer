// Zeichnet die Vergleichstafel: zwei Fassungen deckungsgleich nebeneinander oder in einem geteilten Bild. Gerechnet wird
// in Tafelpunkten (Breite 1080 hochkant, 1920 quer), `scale` bringt sie auf Seitenpixel.

import type { Affine } from "../compare";
import type { Rect } from "../himmelsraster";
import type { Use } from "../quellen";
import { CREAM, ellipsis, fitFont, GOLD, GREY, MONO, NIGHT, SANS, SERIF, spaced } from "../tafeln/stil";
import { type Imprint, planImprint } from "../teilen/impressum";
import type { Page } from "../teilen/vorgaben";
import type { Pane } from "./flaeche";

export type CompareStyle = "neben" | "geteilt";

export interface CompareSheet {
  style: CompareStyle;
  page: Page;
  scale: number;
  width: number;
  height: number;
  upright: boolean;
  /** Eine Fläche je Fassung, beim geteilten Bild nur eine für beide */
  panes: Rect[];
  /** Unterkante des verdeckten Streifens oben und Oberkante der Fußzeile */
  top: number;
  bottom: number;
}

export interface SideText {
  /** Groß, z. B. `6 h 28 min` */
  main: string;
  /** Gold, z. B. `8. Dezember 2026` */
  date: string;
  /** Grau, z. B. `1.119 Aufnahmen · 5 Nächte · Siril` */
  detail: string;
}

export interface CompareText {
  name: string;
  code: string;
  /** Überschrift rechts oben, leer heißt aus */
  headline: string;
  left: SideText;
  right: SideText;
  copyright: string;
  uses: Set<Use>;
}

/** Ein Foto und seine Lage in den Pixeln der Bezugsfassung. */
export interface Side {
  picture: HTMLImageElement;
  transform: Affine;
}

const GAP_WIDE = 44;
const GAP_TALL = 40;

/** Abstand der Fußzeile zum unteren Rand, im Druck rund 4 mm */
const FOOT_MARGIN = 24;
const marginOf = (style: CompareStyle, upright: boolean) => (style === "geteilt" ? 48 : upright ? GAP_TALL : GAP_WIDE);

/** Fußzeile der Tafel. Ihre Höhe braucht schon `planCompare`. */
export function compareFoot(context: CanvasRenderingContext2D, page: Page, style: CompareStyle, text: Pick<CompareText, "copyright" | "uses">): Imprint {
  const upright = page.trim.width <= page.trim.height;
  const width = (upright ? 1080 : 1920) - 2 * marginOf(style, upright);
  const sizes = upright ? { copyrightSize: 22, creditSize: 18 } : { copyrightSize: 15, creditSize: 13 };
  return planImprint(context, text.copyright, text.uses, width, sizes);
}

/** `foot` ist die Höhe der Fußzeile aus `compareFoot`, die Bilder lassen ihr den Platz. */
export function planCompare(page: Page, style: CompareStyle, foot: number): CompareSheet {
  const upright = page.trim.width <= page.trim.height;
  const width = upright ? 1080 : 1920;
  const scale = page.trim.width / width;
  const height = page.trim.height / scale;
  const bleed = page.bleed / scale;
  const strip = (above: boolean) =>
    page.covered.filter((rect) => rect.y <= page.trim.y === above).reduce((sum, rect) => sum + rect.height, 0) / scale;
  const top = strip(true);
  /** Oberkante der Fußzeile */
  const bottom = height - strip(false) - FOOT_MARGIN - foot;
  const base = { style, page, scale, width, height, upright, top, bottom };
  if (style === "geteilt") {
    return { ...base, panes: [{ x: -bleed, y: -bleed, width: width + 2 * bleed, height: height + 2 * bleed }] };
  }
  const gap = upright ? GAP_TALL : GAP_WIDE;
  const paneWidth = (width - 3 * gap) / 2;
  const y = top + (upright ? 132 : 112);
  const paneHeight = bottom - y - (upright ? 166 : 94);
  return {
    ...base,
    panes: [gap, 2 * gap + paneWidth].map((x) => ({ x, y, width: paneWidth, height: paneHeight })),
  };
}

/** Seitenpixel je Bildpixel der Bezugsfassung, für die Schärfe im Druck. */
export const paneScale = (sheet: CompareSheet, pane: Pane): number => (sheet.panes[0]!.width * sheet.scale) / pane.width;

function drawSide(context: CanvasRenderingContext2D, { picture, transform }: Side, pane: Pane, rect: Rect): void {
  const k = rect.width / pane.width;
  context.save();
  context.translate(rect.x + rect.width / 2, rect.y + rect.height / 2);
  context.scale(k, k);
  context.translate(-pane.cx, -pane.cy);
  context.transform(...transform);
  context.drawImage(picture, 0, 0);
  context.restore();
}

function clipTo(context: CanvasRenderingContext2D, points: [number, number][]): void {
  context.beginPath();
  points.forEach(([x, y], index) => (index ? context.lineTo(x, y) : context.moveTo(x, y)));
  context.closePath();
  context.clip();
}

function drawHead(context: CanvasRenderingContext2D, sheet: CompareSheet, text: CompareText): void {
  const { upright, width, top } = sheet;
  const left = upright ? GAP_TALL : GAP_WIDE;
  let right = width - left;
  const size = upright ? 62 : 50;
  const y = top + (upright ? 94 : 80);
  // Erst die Überschrift rechts: Name und Kennung bekommen, was übrig bleibt.
  if (text.headline && !upright) {
    context.fillStyle = GOLD;
    context.font = `600 14px ${SANS}`;
    context.letterSpacing = "2.8px";
    const shown = ellipsis(context, text.headline.toUpperCase(), width / 2 - 80);
    const used = context.measureText(shown).width;
    context.letterSpacing = "0px";
    spaced(context, shown, right - used, y - 6, 2.8);
    right -= used + 40;
  }
  context.fillStyle = CREAM;
  fitFont(context, text.name, (value) => `400 ${value}px ${SERIF}`, size, 26, (right - left) * 0.8);
  const name = ellipsis(context, text.name, right - left);
  context.fillText(name, left, y);
  const after = left + context.measureText(name).width + 20;
  if (text.code) {
    context.fillStyle = GREY;
    context.font = `400 ${upright ? 28 : 20}px ${MONO}`;
    // Eine angeschnittene Kennung wie „M…“ sagt nichts, dann lieber keine.
    if (context.measureText(text.code).width <= right - after) context.fillText(text.code, after, y);
  }
}

function drawBeside(context: CanvasRenderingContext2D, sheet: CompareSheet, sides: [Side, Side], pane: Pane, text: CompareText): void {
  const { upright } = sheet;
  drawHead(context, sheet, text);
  sheet.panes.forEach((rect, index) => {
    const side = sides[index]!;
    const own = index ? text.right : text.left;
    context.save();
    context.beginPath();
    context.rect(rect.x, rect.y, rect.width, rect.height);
    context.clip();
    drawSide(context, side, pane, rect);
    context.restore();
    const below = rect.y + rect.height;
    if (upright) {
      context.fillStyle = CREAM;
      fitFont(context, own.main, (value) => `500 ${value}px ${SANS}`, 44, 26, rect.width);
      context.fillText(ellipsis(context, own.main, rect.width), rect.x, below + 54);
      context.fillStyle = GOLD;
      context.font = `400 28px ${SANS}`;
      context.fillText(ellipsis(context, own.date, rect.width), rect.x, below + 98);
      context.fillStyle = GREY;
      context.font = `400 24px ${SANS}`;
      context.fillText(ellipsis(context, own.detail, rect.width), rect.x, below + 138);
      return;
    }
    context.fillStyle = GOLD;
    context.font = `400 19px ${SANS}`;
    const date = ellipsis(context, own.date, rect.width * 0.5);
    const dateWidth = context.measureText(date).width;
    context.textAlign = "right";
    context.fillText(date, rect.x + rect.width, below + 42);
    context.textAlign = "left";
    context.fillStyle = CREAM;
    context.font = `500 30px ${SANS}`;
    context.fillText(ellipsis(context, own.main, rect.width - dateWidth - 24), rect.x, below + 44);
    context.fillStyle = GREY;
    context.font = `400 17px ${SANS}`;
    context.fillText(ellipsis(context, own.detail, rect.width), rect.x, below + 72);
  });
}

/** Die Trennlinie steht schräg: oben um diesen Anteil der Breite nach rechts, unten nach links. */
const SLANT = 0.08;

function drawSplit(context: CanvasRenderingContext2D, sheet: CompareSheet, sides: [Side, Side], pane: Pane, text: CompareText, split: number): void {
  const { width, upright, top, bottom } = sheet;
  const rect = sheet.panes[0]!;
  const right = rect.x + rect.width;
  const low = rect.y + rect.height;
  const middle = split * width;
  const lean = SLANT * width;
  // Über die Seite hinaus verlängert, damit die Linie im Beschnitt gerade weiterläuft.
  const at = (y: number) => middle + lean * (1 - (2 * y) / sheet.height);
  const line: [[number, number], [number, number]] = [[at(rect.y), rect.y], [at(low), low]];
  context.save();
  clipTo(context, [[rect.x, rect.y], line[0], line[1], [rect.x, low]]);
  drawSide(context, sides[0], pane, rect);
  context.restore();
  context.save();
  clipTo(context, [line[0], [right, rect.y], [right, low], line[1]]);
  drawSide(context, sides[1], pane, rect);
  context.restore();

  const k = upright ? 1 : 0.8;
  const base = bottom - 30 * k;
  const shade = context.createLinearGradient(0, base - 320 * k, 0, low);
  shade.addColorStop(0, "rgb(8 10 17 / 0%)");
  shade.addColorStop(0.6, "rgb(8 10 17 / 70%)");
  shade.addColorStop(1, "rgb(8 10 17 / 94%)");
  context.strokeStyle = GOLD;
  context.lineWidth = 3 * k;
  context.beginPath();
  context.moveTo(...line[0]);
  context.lineTo(...line[1]);
  context.stroke();
  context.fillStyle = shade;
  context.fillRect(rect.x, base - 320 * k, rect.width, low - base + 320 * k);

  const margin = 48;
  const room = (width - 2 * margin) / 2 - 30;
  for (const [own, align, x] of [[text.left, "left", margin], [text.right, "right", width - margin]] as const) {
    context.textAlign = align;
    context.fillStyle = CREAM;
    fitFont(context, own.main, (value) => `500 ${value}px ${SANS}`, 52 * k, 24, room);
    context.fillText(ellipsis(context, own.main, room), x, base - 40 * k);
    context.fillStyle = GOLD;
    context.font = `400 ${28 * k}px ${SANS}`;
    context.fillText(ellipsis(context, own.date, room), x, base + 4 * k);
  }
  context.textAlign = "left";
  context.save();
  context.shadowColor = "rgb(0 0 0 / 85%)";
  context.shadowBlur = 14;
  context.fillStyle = CREAM;
  const size = fitFont(context, text.name, (value) => `400 ${value}px ${SERIF}`, 62 * k, 26, width - 2 * margin);
  context.fillText(ellipsis(context, text.name, width - 2 * margin), margin, top + 40 + size);
  context.restore();
}

/** Zeichnet die ganze Seite. Das Canvas ist schon so groß wie `sheet.page`, `split` ist die Trennlinie (0 bis 1). */
export function drawCompare(
  context: CanvasRenderingContext2D,
  sheet: CompareSheet,
  sides: [Side, Side],
  pane: Pane,
  text: CompareText,
  split: number,
): void {
  const { page, scale, bottom, upright } = sheet;
  context.save();
  context.resetTransform();
  context.fillStyle = NIGHT;
  context.fillRect(0, 0, page.width, page.height);
  context.setTransform(scale, 0, 0, scale, page.trim.x, page.trim.y);
  context.textBaseline = "alphabetic";
  context.textAlign = "left";
  context.imageSmoothingQuality = "high";
  if (sheet.style === "neben") drawBeside(context, sheet, sides, pane, text);
  else drawSplit(context, sheet, sides, pane, text, split);
  compareFoot(context, page, sheet.style, text).draw(context, marginOf(sheet.style, upright), bottom);
  context.restore();
}
