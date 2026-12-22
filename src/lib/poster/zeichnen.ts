// Zeichnet das Jahresposter: Mosaik für den Druck, Einzelbild ohne Namen und Serie für Instagram. Gerechnet wird in
// Posterpunkten (Breite 1200 im Druck, 1080 am Handy), `scale` bringt sie auf Seitenpixel.

import type { Rect } from "../himmelsraster";
import type { Use } from "../quellen";
import { CARD, CREAM, ellipsis, fitFont, GOLD, GREY, MONO, NIGHT, SANS, SERIF, spaced, wrap } from "../tafeln/stil";
import { type Imprint, type ImprintStyle, planImprint } from "../teilen/impressum";
import type { Page } from "../teilen/vorgaben";
import { planMosaic, planRows, seriesPages, type TileView, viewRect } from "./raster";

export type PosterStyle = "mosaik" | "einzeln" | "serie";

export interface PosterTile {
  key: string;
  name: string;
  /** Belichtung oder Katalognummer */
  detail: string;
  picture: HTMLImageElement | null;
  view: TileView;
}

export interface PosterText {
  title: string;
  year: string;
  /** Wert und Beschriftung, z. B. `100 h`, `Belichtung` */
  stats: [string, string][];
  copyright: string;
  uses: Set<Use>;
}

export interface PosterSheet {
  style: PosterStyle;
  page: Page;
  /** Seitenpixel je Posterpunkt */
  scale: number;
  /** Größe des Endformats in Posterpunkten */
  width: number;
  height: number;
  /** Fläche des Titelfotos in Posterpunkten, `null` ohne */
  hero: Rect | null;
  /** Fotoflächen der Kacheln und ihre Stelle in der Reihenfolge */
  tiles: { rect: Rect; index: number }[];
  /** Seite der Serie ab 0 und Zahl der Seiten, sonst 0 und 1 */
  part: number;
  parts: number;
}

const PER_PAGE = 9;
/** Platz für Name und Belichtung unter einer Kachel der Serie */
const CAPTION = 74;

/** Abstand der Fußzeile zum unteren Rand, im Druck rund 4 mm */
const FOOT_MARGIN = 24;
const FOOT: Record<PosterStyle, ImprintStyle> = {
  mosaik: { copyrightSize: 12, creditSize: 11 },
  einzeln: { copyrightSize: 22, creditSize: 18 },
  serie: { copyrightSize: 22, creditSize: 18 },
};

const posterWidth = (page: Page, style: PosterStyle): number =>
  style === "mosaik" ? (page.trim.width > page.trim.height ? 1600 : 1200) : 1080;

/** Fußzeile des Posters. Das Einzelbild zeigt keine Katalogdaten, dort steht nur der Name. */
export function posterFoot(context: CanvasRenderingContext2D, page: Page, style: PosterStyle, text: Pick<PosterText, "copyright" | "uses">): Imprint {
  const inset = style === "mosaik" ? 36 : 48;
  return planImprint(context, text.copyright, style === "einzeln" ? [] : text.uses, posterWidth(page, style) - 2 * inset, FOOT[style]);
}

export const partsOf = (style: PosterStyle, count: number): number =>
  style === "serie" ? 1 + seriesPages(count, PER_PAGE).length : 1;

/** `foot` ist die Höhe der Fußzeile aus `posterFoot`, das Raster lässt ihr den Platz. */
export function planPoster(page: Page, style: PosterStyle, count: number, heroAspect: number | null, part = 0, foot = 28): PosterSheet {
  const width = posterWidth(page, style);
  const scale = page.trim.width / width;
  const height = page.trim.height / scale;
  const bleed = page.bleed / scale;
  const base = { style, page, scale, width, height, part: 0, parts: 1 };
  /** So viel bleibt unter dem Raster frei */
  const below = FOOT_MARGIN + foot + (style === "mosaik" ? 12 : 16);
  if (style === "mosaik") {
    const area = { x: 36, y: 150, width: width - 72, height: height - 150 - below };
    const { hero, tiles } = planMosaic(count, area, 6, heroAspect);
    return { ...base, hero, tiles: tiles.map((rect, index) => ({ rect, index })) };
  }
  if (style === "einzeln") {
    const top = Math.round(height * 0.46);
    const area = { x: 48, y: top, width: width - 96, height: height - top - below };
    const hero = { x: -bleed, y: -bleed, width: width + 2 * bleed, height: (count ? top + 30 : height) + bleed };
    return { ...base, hero: heroAspect === null ? null : hero, tiles: planRows(count, area, 8, 0.68).map((rect, index) => ({ rect, index })) };
  }
  const groups = seriesPages(count, PER_PAGE);
  const parts = groups.length + 1;
  const own = Math.min(Math.max(0, part), parts - 1);
  if (own === 0) {
    const hero = { x: -bleed, y: -bleed, width: width + 2 * bleed, height: height + 2 * bleed };
    return { ...base, hero: heroAspect === null ? null : hero, tiles: [], part: 0, parts };
  }
  const first = groups.slice(0, own - 1).reduce((sum, size) => sum + size, 0);
  const area = { x: 48, y: 96, width: width - 96, height: height - 96 - below };
  const cells = planRows(groups[own - 1] ?? 0, area, 18, 0.8);
  const tiles = cells.map((rect, index) => ({ rect: { ...rect, height: rect.height - CAPTION }, index: first + index }));
  return { ...base, hero: null, tiles, part: own, parts };
}

/** Fläche in Pixeln der Seite. */
export function onPage(sheet: PosterSheet, rect: Rect): Rect {
  const { scale, page } = sheet;
  return { x: page.trim.x + rect.x * scale, y: page.trim.y + rect.y * scale, width: rect.width * scale, height: rect.height * scale };
}

/** Kachel unter einem Seitenpixel: Stelle in der Reihenfolge, `hero` für das Titelbild, `null` daneben. */
export function tileAt(sheet: PosterSheet, x: number, y: number): number | "hero" | null {
  const inside = (rect: Rect) => {
    const own = onPage(sheet, rect);
    return x >= own.x && y >= own.y && x < own.x + own.width && y < own.y + own.height;
  };
  const tile = sheet.tiles.find(({ rect }) => inside(rect));
  if (tile) return tile.index;
  return sheet.hero && inside(sheet.hero) ? "hero" : null;
}

function drawPhoto(context: CanvasRenderingContext2D, tile: PosterTile, rect: Rect): void {
  const { picture } = tile;
  if (!picture) {
    context.fillStyle = CARD;
    context.fillRect(rect.x, rect.y, rect.width, rect.height);
    return;
  }
  const photo = { width: picture.naturalWidth, height: picture.naturalHeight };
  const part = viewRect(tile.view, photo, rect.width / rect.height);
  context.drawImage(picture, part.x, part.y, part.width, part.height, rect.x, rect.y, rect.width, rect.height);
}

/** Name und Belichtung unten im Foto, auf einem Verlauf. */
function drawInnerCaption(context: CanvasRenderingContext2D, tile: PosterTile, rect: Rect, size: number): void {
  const pad = size * 0.62;
  const room = rect.width - 2 * pad;
  const longest = tile.name.split(/\s+/).reduce((a, b) => (b.length > a.length ? b : a), "");
  const own = fitFont(context, longest, (value) => `400 ${value}px ${SERIF}`, size, Math.min(size, 8), room);
  const lines = wrap(context, tile.name, room, 2);
  const small = Math.max(own * 0.62, 7.5);
  const block = lines.length * own * 1.12 + (tile.detail ? small * 1.5 : 0) + pad * 0.8;
  const bottom = rect.y + rect.height;
  const shade = context.createLinearGradient(0, bottom - block * 1.9, 0, bottom);
  shade.addColorStop(0, "rgb(8 10 17 / 0%)");
  shade.addColorStop(0.5, "rgb(8 10 17 / 52%)");
  shade.addColorStop(1, "rgb(8 10 17 / 88%)");
  context.fillStyle = shade;
  context.fillRect(rect.x, Math.max(rect.y, bottom - block * 1.9), rect.width, Math.min(rect.height, block * 1.9));
  context.fillStyle = CREAM;
  let y = bottom - block + own;
  for (const line of lines) {
    context.fillText(line, rect.x + pad, y);
    y += own * 1.12;
  }
  if (tile.detail) {
    context.fillStyle = "rgb(236 230 218 / 80%)";
    context.font = `400 ${small}px ${MONO}`;
    context.fillText(ellipsis(context, tile.detail, room), rect.x + pad, bottom - pad * 0.9);
  }
}

/** Zahlen von rechts nach links, jede mit Beschriftung darunter. Gibt den linken Rand zurück. */
function drawStats(context: CanvasRenderingContext2D, stats: [string, string][], right: number, baseline: number, size: number): number {
  const label = size * 0.5;
  let x = right;
  context.textAlign = "left";
  for (const [value, text] of stats.toReversed()) {
    context.font = `400 ${label}px ${SANS}`;
    const below = context.measureText(text).width;
    context.font = `500 ${size}px ${SANS}`;
    x -= Math.max(context.measureText(value).width, below);
    context.fillStyle = CREAM;
    context.fillText(value, x, baseline);
    context.fillStyle = GREY;
    context.font = `400 ${label}px ${SANS}`;
    context.fillText(text, x, baseline + label + 8);
    x -= size * 1.1;
  }
  return x + size * 1.1;
}

/** Titel in gesperrten Goldbuchstaben, gekürzt auf `width`. */
function drawTitle(context: CanvasRenderingContext2D, title: string, x: number, y: number, size: number, width: number): void {
  const spacing = size * 0.2;
  context.fillStyle = GOLD;
  context.font = `600 ${size}px ${SANS}`;
  context.letterSpacing = `${spacing}px`;
  const shown = ellipsis(context, title.toUpperCase(), width);
  context.letterSpacing = "0px";
  spaced(context, shown, x, y, spacing);
}

function drawFoot(context: CanvasRenderingContext2D, sheet: PosterSheet, text: PosterText, left: number): void {
  const foot = posterFoot(context, sheet.page, sheet.style, text);
  foot.draw(context, left, sheet.height - FOOT_MARGIN - foot.height);
}

function drawMosaic(context: CanvasRenderingContext2D, sheet: PosterSheet, hero: PosterTile | null, tiles: (PosterTile | null)[], text: PosterText): void {
  const { width } = sheet;
  context.fillStyle = CREAM;
  context.font = `400 86px ${SERIF}`;
  context.fillText(text.year, 33, 108);
  const yearWidth = context.measureText(text.year).width;
  const left = drawStats(context, text.stats, width - 36, 96, 26);
  drawTitle(context, text.title, 36 + yearWidth + 20, 107, 14, left - 36 - yearWidth - 50);
  if (hero && sheet.hero) {
    drawPhoto(context, hero, sheet.hero);
    drawInnerCaption(context, hero, sheet.hero, Math.min(44, Math.max(16, sheet.hero.width * 0.07)));
  }
  for (const { rect, index } of sheet.tiles) {
    const tile = tiles[index];
    if (!tile) continue;
    drawPhoto(context, tile, rect);
    drawInnerCaption(context, tile, rect, Math.min(30, Math.max(10, rect.width * 0.0875)));
  }
  drawFoot(context, sheet, text, 36);
}

/** Großes Jahr über dem Titelfoto, das nach unten in die Nacht ausläuft. `line` ist die Unterkante der Schrift. */
function drawCover(context: CanvasRenderingContext2D, sheet: PosterSheet, hero: PosterTile | null, text: PosterText, line: number): void {
  const { width } = sheet;
  if (hero && sheet.hero) {
    const { x, y, width: w, height: h } = sheet.hero;
    drawPhoto(context, hero, sheet.hero);
    const shade = context.createLinearGradient(0, line - 420, 0, Math.min(line + 90, y + h));
    shade.addColorStop(0, "rgb(8 10 17 / 0%)");
    shade.addColorStop(0.62, "rgb(8 10 17 / 72%)");
    shade.addColorStop(1, NIGHT);
    context.fillStyle = shade;
    context.fillRect(x, y, w, h + 1);
  }
  drawTitle(context, text.title, 48, line - 146, 24, width - 96);
  context.fillStyle = CREAM;
  context.font = `400 150px ${SERIF}`;
  context.fillText(text.year, 42, line);
  const yearWidth = context.measureText(text.year).width;
  // Die Aufnahmen fallen weg, für drei Zahlen wäre die zweite Zeile zu schmal.
  const [main, ...others] = text.stats.filter(([, label]) => !label.startsWith("Aufnahme")).map(([value, label]) => `${value} ${label}`);
  const room = width - 96 - yearWidth - 40;
  context.textAlign = "right";
  context.font = `500 34px ${SANS}`;
  if (main) context.fillText(ellipsis(context, main, room), width - 48, line - 46);
  context.fillStyle = "rgb(236 230 218 / 78%)";
  context.font = `400 30px ${SANS}`;
  context.fillText(ellipsis(context, others.join(" · "), room), width - 48, line - 2);
  context.textAlign = "left";
}

function drawSingle(context: CanvasRenderingContext2D, sheet: PosterSheet, hero: PosterTile | null, tiles: (PosterTile | null)[], text: PosterText): void {
  const top = sheet.tiles[0]?.rect.y ?? sheet.height - 110;
  drawCover(context, sheet, hero, text, top - 40);
  for (const { rect, index } of sheet.tiles) {
    const tile = tiles[index];
    if (tile) drawPhoto(context, tile, rect);
  }
  drawFoot(context, sheet, text, 48);
}

function drawSeries(context: CanvasRenderingContext2D, sheet: PosterSheet, hero: PosterTile | null, tiles: (PosterTile | null)[], text: PosterText): void {
  const { width, height, part, parts } = sheet;
  if (part === 0) {
    drawCover(context, sheet, hero, text, height - FOOT_MARGIN - posterFoot(context, sheet.page, "serie", text).height - 40);
    if (hero) {
      context.save();
      context.shadowColor = "rgb(0 0 0 / 90%)";
      context.shadowBlur = 10;
      context.fillStyle = CREAM;
      context.font = `400 30px ${SERIF}`;
      context.textAlign = "right";
      context.fillText(ellipsis(context, [hero.name, hero.detail].filter(Boolean).join(" · "), width - 96), width - 48, 66);
      context.restore();
    }
    drawFoot(context, sheet, text, 48);
    return;
  }
  context.fillStyle = GREY;
  context.font = `400 24px ${MONO}`;
  context.textAlign = "right";
  const count = `${part + 1} / ${parts}`;
  context.fillText(count, width - 48, 64);
  const used = context.measureText(count).width;
  context.textAlign = "left";
  drawTitle(context, `${text.title} ${text.year}`, 48, 64, 24, width - 96 - used - 30);
  for (const { rect, index } of sheet.tiles) {
    const tile = tiles[index];
    if (!tile) continue;
    drawPhoto(context, tile, rect);
    const below = rect.y + rect.height;
    context.fillStyle = CREAM;
    fitFont(context, tile.name, (size) => `400 ${size}px ${SERIF}`, 28, 22, rect.width);
    context.fillText(ellipsis(context, tile.name, rect.width), rect.x, below + 34);
    context.fillStyle = GREY;
    context.font = `400 23px ${MONO}`;
    context.fillText(ellipsis(context, tile.detail, rect.width), rect.x, below + 62);
  }
  drawFoot(context, sheet, text, 48);
}

/** Zeichnet die ganze Seite. Das Canvas ist schon so groß wie `sheet.page`. */
export function drawPoster(
  context: CanvasRenderingContext2D,
  sheet: PosterSheet,
  hero: PosterTile | null,
  tiles: (PosterTile | null)[],
  text: PosterText,
): void {
  const { page, scale, style } = sheet;
  context.save();
  context.resetTransform();
  context.fillStyle = NIGHT;
  context.fillRect(0, 0, page.width, page.height);
  context.setTransform(scale, 0, 0, scale, page.trim.x, page.trim.y);
  context.textBaseline = "alphabetic";
  context.textAlign = "left";
  context.imageSmoothingQuality = "high";
  if (style === "mosaik") drawMosaic(context, sheet, hero, tiles, text);
  else if (style === "einzeln") drawSingle(context, sheet, hero, tiles, text);
  else drawSeries(context, sheet, hero, tiles, text);
  context.restore();
}
