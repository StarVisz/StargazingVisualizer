// Galaxien-Tafel nach der Vorlage des Nutzers (Andromeda): je Galaxie ein Ausschnitt mit Nummer, Name in der Farbe
// des Katalogs und Rotverschiebung. Reine Rechnung und Zeichnen.

import type { Galaxy } from "./types";

/** `MESSIER 110` → `M110`, `2MASX J00372055+4238419` → `2MASXJ00372055+4238419`, `MCG +07-02-009` → `MCG+07-02-009`. */
export function shortName(name: string): string {
  const compact = name.replace(/^MESSIER\s+0*/i, "M").replace(/\s+/g, "");
  // Wie in der Vorlage: `MRK 0957` → `Mrk957`, `2MFGC 00511` → `2MFGC511`, `UGC 00394` → `UGC394`.
  const numbered = /^(MRK|UGC|2MFGC|NGC|IC|PGC|LEDA)0*(\d.*)$/i.exec(compact);
  if (!numbered) return compact;
  const prefix = numbered[1]!.toUpperCase() === "MRK" ? "Mrk" : numbered[1]!.toUpperCase();
  return `${prefix}${numbered[2]}`;
}

/** Farbe nach Katalog, wie in der Vorlage: Messier blau, MCG violett, Markarian orange, LEDA/PGC grau, 2MASX braun. */
export function catalogColor(name: string): string {
  const short = shortName(name).toUpperCase();
  if (/^M\d/.test(short)) return "#5d8fe0";
  if (short.startsWith("MCG")) return "#9b7fd8";
  if (short.startsWith("MRK")) return "#e3a24f";
  if (short.startsWith("LEDA") || short.startsWith("PGC")) return "#a9a9a9";
  if (short.startsWith("2MASX")) return "#a87a62";
  if (short.startsWith("2MFGC")) return "#9fcf72";
  if (short.startsWith("NGC") || short.startsWith("IC")) return "#7fb3d5";
  if (short.startsWith("UGC")) return "#d7c16a";
  if (/^(Z|CGCG)/.test(short)) return "#e07a8a";
  return "#c8b48a";
}

/** `z= 0.01805` wie in der Vorlage (Punkt, fünf Stellen). */
export const zText = (z: number) => `z= ${z.toFixed(5)}`;

export interface Tile {
  galaxy: Galaxy;
  /** Lage im Bild (Pixel des geladenen Bildes, 0/0 oben links) */
  x: number;
  y: number;
  /** Seitenlänge des Ausschnitts in Bildpixeln */
  side: number;
}

/**
 * Echte Hintergrund- oder Nachbargalaxie: NED-Typ `G` und, falls bekannt, Rotverschiebung nicht praktisch null. In
 * großen Galaxien wie M31 führt NED sonst Infrarotquellen und Messfelder mit z ≈ 0 auf, die keine eigenen Galaxien
 * sind. M31, M32 und M110 haben |z| um 0,001 und bleiben.
 */
export function isGalaxy(galaxy: Galaxy): boolean {
  return galaxy.kind === "G" && (galaxy.z === null || Math.abs(galaxy.z) >= 0.0002);
}

/** Hellste zuerst (Ks), ohne Helligkeit zuletzt, dann nach Name. */
export function byBrightness(a: Galaxy, b: Galaxy): number {
  const ka = a.magKs ?? Number.POSITIVE_INFINITY;
  const kb = b.magKs ?? Number.POSITIVE_INFINITY;
  return ka - kb || a.name.localeCompare(b.name);
}

/** Ausschnittgröße: das Doppelte der Galaxie, mindestens 64 Pixel, höchstens die kürzere Bildseite. */
export function tileSide(galaxy: Galaxy, arcsecPerPixel: number, width: number, height: number): number {
  const diameter = galaxy.diameterArcsec ? galaxy.diameterArcsec / arcsecPerPixel : 0;
  return Math.round(Math.min(Math.min(width, height), Math.max(64, diameter * 2)));
}

export const COLUMNS = 10;
export const TILE = 150;
const GAP_X = 24;
const LABEL = 22;
const GAP_Y = 10;

/** Größe der fertigen Tafel. */
export function sheetSize(count: number): [number, number] {
  const rows = Math.max(1, Math.ceil(count / COLUMNS));
  return [COLUMNS * (TILE + GAP_X) + GAP_X, rows * (TILE + LABEL + GAP_Y) + GAP_Y];
}

/** Zeichnet die Tafel. `picture` ist das ganze Foto in der Größe, auf die sich `tiles` beziehen. */
export function drawSheet(context: CanvasRenderingContext2D, picture: CanvasImageSource, tiles: Tile[]): void {
  const [width, height] = sheetSize(tiles.length);
  context.fillStyle = "#000";
  context.fillRect(0, 0, width, height);
  context.textBaseline = "alphabetic";
  tiles.forEach((tile, index) => {
    const column = index % COLUMNS;
    const row = Math.floor(index / COLUMNS);
    const left = GAP_X + column * (TILE + GAP_X);
    const top = GAP_Y + row * (TILE + LABEL + GAP_Y) + LABEL;
    const color = catalogColor(tile.galaxy.name);

    context.save();
    context.beginPath();
    context.rect(left, top, TILE, TILE);
    context.clip();
    context.fillStyle = "#05060a";
    context.fillRect(left, top, TILE, TILE);
    context.imageSmoothingQuality = "high";
    context.drawImage(picture, tile.x - tile.side / 2, tile.y - tile.side / 2, tile.side, tile.side, left, top, TILE, TILE);
    context.restore();

    context.strokeStyle = color;
    context.globalAlpha = 0.55;
    context.lineWidth = 1;
    context.strokeRect(left + 0.5, top + 0.5, TILE - 1, TILE - 1);
    context.globalAlpha = 1;

    context.fillStyle = color;
    context.font = '12px "Inter Variable", "Segoe UI", sans-serif';
    context.textAlign = "center";
    const name = shortName(tile.galaxy.name);
    let shown = name;
    while (shown.length > 4 && context.measureText(shown).width > TILE + GAP_X - 6) shown = `${shown.slice(0, -2)}…`;
    context.fillText(shown, left + TILE / 2, top - 7);

    context.textAlign = "left";
    context.fillStyle = "#fff";
    context.font = '17px "Inter Variable", "Segoe UI", sans-serif';
    context.shadowColor = "rgb(0 0 0 / 80%)";
    context.shadowBlur = 3;
    context.fillText(String(index + 1), left + 5, top + 19);
    if (tile.galaxy.z !== null) {
      context.textAlign = "center";
      context.font = '12px "Inter Variable", "Segoe UI", sans-serif';
      context.fillText(zText(tile.galaxy.z), left + TILE / 2, top + TILE - 7);
    }
    context.shadowBlur = 0;
  });
}

/** Kataloge in der Reihenfolge der Legende, mit Farbe wie `catalogColor`. */
const CATALOGS: [string, string][] = [
  ["M1", "Messier"],
  ["NGC1", "NGC/IC"],
  ["UGC1", "UGC"],
  ["MCG", "MCG"],
  ["MRK", "Markarian"],
  ["Z1", "Zwicky"],
  ["2MASX", "2MASX"],
  ["2MFGC", "2MFGC"],
  ["LEDA", "LEDA/PGC"],
  ["X", "andere"],
];

/** Kataloge, die unter den Galaxien vorkommen, mit Farbe, für die Legende. */
export function catalogLegend(names: string[]): { label: string; color: string }[] {
  const used = new Set(names.map(catalogColor));
  return CATALOGS.map(([sample, label]) => ({ label, color: catalogColor(sample) })).filter((entry) => used.has(entry.color));
}

/**
 * Übersicht: das ganze Foto mit nummerierten Kreisen an den Galaxien. `scale` = Ausgabe je Bildpixel. Die Nummer
 * sucht sich unter acht Richtungen die erste, die keine andere Nummer und keinen anderen Kreis überdeckt.
 */
export function drawOverview(context: CanvasRenderingContext2D, picture: CanvasImageSource, width: number, height: number, tiles: Tile[], scale: number): void {
  context.drawImage(picture, 0, 0, width, height);
  context.lineWidth = 1.5;
  context.font = '600 14px "Inter Variable", "Segoe UI", sans-serif';
  context.shadowColor = "rgb(0 0 0 / 85%)";
  context.shadowBlur = 3;
  const circles = tiles.map((tile) => ({
    x: tile.x * scale,
    y: tile.y * scale,
    radius: Math.max(9, (tile.side / 2) * scale * 0.5),
  }));
  const taken: [number, number, number, number][] = circles.map(({ x, y, radius }) => [x - radius, y - radius, x + radius, y + radius]);
  const free = (box: [number, number, number, number], own: number) =>
    box[0] >= 0 &&
    box[1] >= 0 &&
    box[2] <= width &&
    box[3] <= height &&
    !taken.some((other, index) => index !== own && box[0] < other[2] && box[2] > other[0] && box[1] < other[3] && box[3] > other[1]);
  tiles.forEach((tile, index) => {
    const { x, y, radius } = circles[index]!;
    context.strokeStyle = catalogColor(tile.galaxy.name);
    context.beginPath();
    context.arc(x, y, radius, 0, 2 * Math.PI);
    context.stroke();
    const text = String(index + 1);
    const textWidth = context.measureText(text).width;
    const reach = radius * 0.75 + 3;
    const boxes = [
      [1, -1],
      [1, 1],
      [-1, -1],
      [-1, 1],
      [1, 0],
      [-1, 0],
      [0, -1],
      [0, 1],
    ].map(([dx, dy]): [number, number, number, number] => {
      const left = dx! > 0 ? x + reach : dx! < 0 ? x - reach - textWidth : x - textWidth / 2;
      const bottom = dy! < 0 ? y - reach : dy! > 0 ? y + reach + 14 : y + 5;
      return [left - 1, bottom - 14, left + textWidth + 1, bottom + 2];
    });
    const box = boxes.find((candidate) => free(candidate, index)) ?? boxes[0]!;
    taken.push(box);
    context.fillStyle = "#fff";
    context.fillText(text, box[0] + 1, box[3] - 2);
  });
  context.shadowBlur = 0;
}

export interface PosterText {
  /** Name des Objekts, z. B. `Andromedagalaxie` */
  title: string;
  /** Kennung, z. B. `M 31` */
  code: string;
  /** z. B. `120 von 386 Galaxien mit Rotverschiebung` */
  summary: string;
  copyright: string;
}

const POSTER_MARGIN = 24;
const POSTER_HEAD = 118;
const POSTER_LEGEND = 64;
const POSTER_FOOT = 64;
/** Höchste Höhe des Fotos im Poster; höhere Fotos werden schmaler gezeigt. */
const POSTER_IMAGE_MAX = 2600;

/** Lage des Fotos im Gesamtposter und Größe des Posters. */
export function posterLayout(imageWidth: number, imageHeight: number, count: number) {
  const [sheetWidth, sheetHeight] = sheetSize(count);
  const inner = sheetWidth - 2 * POSTER_MARGIN;
  const scale = Math.min(inner / imageWidth, POSTER_IMAGE_MAX / imageHeight);
  const width = Math.round(imageWidth * scale);
  const height = Math.round(imageHeight * scale);
  const image = { x: Math.round((sheetWidth - width) / 2), y: POSTER_HEAD, width, height, scale };
  const sheetTop = POSTER_HEAD + height + POSTER_LEGEND;
  return { width: sheetWidth, height: sheetTop + sheetHeight + POSTER_FOOT, image, sheetTop };
}

/**
 * Gesamtübersicht wie die Andromeda-Vorlage in einem Bild: Kopf, Foto mit nummerierten Galaxien, Farblegende der
 * Kataloge, darunter alle Kacheln. `decorate` zeichnet nach dem Foto weitere Einzeichnungen (Gitter, Kompass) hinein.
 */
export function drawPoster(
  context: CanvasRenderingContext2D,
  picture: CanvasImageSource & { width: number; height: number },
  tiles: Tile[],
  text: PosterText,
  decorate?: (rect: { x: number; y: number; width: number; height: number }, scale: number) => void,
): void {
  const layout = posterLayout(picture.width, picture.height, tiles.length);
  const sans = '"Inter Variable", "Segoe UI", sans-serif';
  context.fillStyle = "#000";
  context.fillRect(0, 0, layout.width, layout.height);
  context.textBaseline = "alphabetic";

  const left = POSTER_MARGIN;
  const right = layout.width - POSTER_MARGIN;
  context.textAlign = "left";
  context.fillStyle = "#d2ae6d";
  context.font = `600 13px ${sans}`;
  context.letterSpacing = "2.4px";
  context.fillText("GALAXIEN IM BILD", left, 40);
  context.letterSpacing = "0px";
  context.fillStyle = "#ece6da";
  context.font = '400 42px "Source Serif 4 Variable", Georgia, serif';
  context.fillText(text.title, left - 2, 90);
  const titleWidth = context.measureText(text.title).width;
  if (text.code && text.code !== text.title) {
    context.fillStyle = "#949ead";
    context.font = '400 18px "JetBrains Mono Variable", Consolas, monospace';
    context.fillText(text.code, left + titleWidth + 16, 90);
  }
  context.textAlign = "right";
  context.fillStyle = "#949ead";
  context.font = `400 16px ${sans}`;
  context.fillText(text.summary, right, 90);
  context.textAlign = "left";

  const { image } = layout;
  context.save();
  context.translate(image.x, image.y);
  drawOverview(context, picture, image.width, image.height, tiles, image.scale);
  context.restore();
  decorate?.({ x: image.x, y: image.y, width: image.width, height: image.height }, image.scale);
  context.strokeStyle = "rgb(236 230 218 / 18%)";
  context.lineWidth = 1;
  context.strokeRect(image.x - 0.5, image.y - 0.5, image.width + 1, image.height + 1);

  let x = left;
  const legendY = image.y + image.height + 38;
  context.font = `400 14px ${sans}`;
  for (const entry of catalogLegend(tiles.map((tile) => tile.galaxy.name))) {
    context.fillStyle = entry.color;
    context.beginPath();
    context.arc(x + 6, legendY - 5, 6, 0, 2 * Math.PI);
    context.fill();
    context.fillStyle = "#ece6da";
    context.fillText(entry.label, x + 18, legendY);
    x += context.measureText(entry.label).width + 44;
  }

  context.save();
  context.translate(0, layout.sheetTop);
  drawSheet(context, picture, tiles);
  context.restore();

  const footY = layout.height - 26;
  context.fillStyle = "rgb(236 230 218 / 22%)";
  context.fillRect(left, footY - 24, right - left, 1);
  context.fillStyle = "#ece6da";
  context.font = `400 15px ${sans}`;
  if (text.copyright) context.fillText(text.copyright, left, footY);
  context.textAlign = "right";
  context.fillStyle = "#6b7483";
  context.font = `400 13px ${sans}`;
  context.fillText("Galaxien: NED-LVS, NASA/IPAC Extragalactic Database (Cook et al. 2023)", right, footY);
  context.textAlign = "left";
}
