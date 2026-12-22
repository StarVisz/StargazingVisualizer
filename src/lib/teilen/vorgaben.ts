// Exportziele: Größe, Beschnitt, Schrift und Schärfe je Ziel. Reine Rechnung, gezeichnet wird anderswo.

import type { Rect } from "../himmelsraster";
import { makeStage, type Stage } from "../tafeln/layout";

export type TargetId =
  | "voll"
  | "3200"
  | "1600"
  | "verschicken"
  | "handy"
  | "instagram-4x5"
  | "instagram-3x4"
  | "instagram-9x16"
  | "astrobin"
  | "druck-a4"
  | "druck-a3"
  | "druck-30x40";
export type TargetGroup = "frei" | "handy" | "instagram" | "astrobin" | "druck";

export interface PrintSize {
  /** Endformat nach dem Schneiden in mm, kurze und lange Seite */
  short: number;
  long: number;
  /** Beschnitt je Seite in mm */
  bleed: number;
  dpi: number;
}

export interface Target {
  id: TargetId;
  group: TargetGroup;
  label: string;
  hint: string;
  /** Feste Maße in Pixeln (kurze, lange Seite). `null`: Das Bild behält sein Seitenverhältnis. */
  size: [number, number] | null;
  /** Nur ohne feste Maße: längste Kante höchstens so lang, 0 = volle Auflösung. Vergrößert wird dabei nie. */
  longEdge: number;
  /** Druckmaße, `size` ist dann `null` und ergibt sich aus mm und dpi */
  print: PrintSize | null;
  /** Nur im Hochformat sinnvoll (Handy, Instagram) */
  upright: boolean;
  /**
   * Breite der gedachten Bildschirmfläche an der kurzen Seite: Auf ihr ist die Schrift der Beschriftung 11 bis 22 px
   * groß. Kleiner heißt größere Schrift. `null`: der Nutzer wählt die Schriftgröße wie bisher.
   */
  shortUnits: number | null;
  /** Anteil der Höhe oben und unten, den Uhr, Knöpfe oder Namen der App verdecken */
  covered: { top: number; bottom: number };
  file: "jpg" | "png";
}

const A4: PrintSize = { short: 210, long: 297, bleed: 3, dpi: 300 };
const A3: PrintSize = { short: 297, long: 420, bleed: 3, dpi: 300 };
const CM30X40: PrintSize = { short: 300, long: 400, bleed: 3, dpi: 300 };
const OPEN = { top: 0, bottom: 0 };

export const TARGETS: readonly Target[] = [
  { id: "voll", group: "frei", label: "Volle Auflösung", hint: "So groß wie das Original", size: null, longEdge: 0, print: null, upright: false, shortUnits: null, covered: OPEN, file: "png" },
  { id: "3200", group: "frei", label: "3200 px", hint: "Lange Kante 3200 px", size: null, longEdge: 3200, print: null, upright: false, shortUnits: null, covered: OPEN, file: "png" },
  { id: "1600", group: "frei", label: "1600 px", hint: "Lange Kante 1600 px", size: null, longEdge: 1600, print: null, upright: false, shortUnits: null, covered: OPEN, file: "png" },
  { id: "verschicken", group: "handy", label: "Verschicken", hint: "Ganzes Bild für WhatsApp, Signal und Mail", size: null, longEdge: 2048, print: null, upright: false, shortUnits: 560, covered: OPEN, file: "jpg" },
  { id: "handy", group: "handy", label: "Hintergrund", hint: "Füllt den Handybildschirm, oben bleibt Platz für die Uhr", size: [1440, 3120], longEdge: 0, print: null, upright: true, shortUnits: 480, covered: { top: 0.24, bottom: 0.1 }, file: "jpg" },
  { id: "instagram-4x5", group: "instagram", label: "Beitrag 4:5", hint: "1080 × 1350 px", size: [1080, 1350], longEdge: 0, print: null, upright: true, shortUnits: 480, covered: OPEN, file: "jpg" },
  { id: "instagram-3x4", group: "instagram", label: "Beitrag 3:4", hint: "1080 × 1440 px, so zeigt es auch das Profilraster", size: [1080, 1440], longEdge: 0, print: null, upright: true, shortUnits: 480, covered: OPEN, file: "jpg" },
  { id: "instagram-9x16", group: "instagram", label: "Story 9:16", hint: "1080 × 1920 px, oben und unten liegen Knöpfe darüber", size: [1080, 1920], longEdge: 0, print: null, upright: true, shortUnits: 480, covered: { top: 0.13, bottom: 0.16 }, file: "jpg" },
  { id: "astrobin", group: "astrobin", label: "AstroBin", hint: "Ganzes Bild in voller Auflösung", size: null, longEdge: 0, print: null, upright: false, shortUnits: null, covered: OPEN, file: "jpg" },
  { id: "druck-a4", group: "druck", label: "A4", hint: "21 × 29,7 cm, 300 dpi, 3 mm Beschnitt", size: null, longEdge: 0, print: A4, upright: false, shortUnits: 1000, covered: OPEN, file: "jpg" },
  { id: "druck-a3", group: "druck", label: "A3", hint: "29,7 × 42 cm, 300 dpi, 3 mm Beschnitt", size: null, longEdge: 0, print: A3, upright: false, shortUnits: 1200, covered: OPEN, file: "jpg" },
  { id: "druck-30x40", group: "druck", label: "30 × 40 cm", hint: "300 dpi, 3 mm Beschnitt", size: null, longEdge: 0, print: CM30X40, upright: false, shortUnits: 1200, covered: OPEN, file: "jpg" },
];

export const GROUPS: readonly [TargetGroup, string][] = [
  ["frei", "Frei"],
  ["handy", "Handy"],
  ["instagram", "Instagram"],
  ["astrobin", "AstroBin"],
  ["druck", "Druck"],
];

export const targetOf = (id: TargetId): Target => TARGETS.find((target) => target.id === id) ?? TARGETS[0]!;

/** Seite der fertigen Datei, alle Maße in Pixeln. */
export interface Page {
  /** Ganze Datei samt Beschnitt */
  width: number;
  height: number;
  /** Beschnitt je Seite, 0 ohne Druck */
  bleed: number;
  /** Was nach dem Schneiden übrig bleibt, ohne Druck die ganze Datei */
  trim: Rect;
  /** Nur im Druck */
  dpi: number | null;
  /** Streifen, die Uhr oder Knöpfe verdecken. Dorthin kommt keine Schrift. */
  covered: Rect[];
}

const MM_PER_INCH = 25.4;
const CM_PER_INCH = 2.54;
const GOOD_PRINT_DPI = 200;
const SOFT_PRINT_DPI = 150;
const GOOD_SCREEN_SCALE = 1.5;
const SOFT_SCREEN_SCALE = 2.5;

/**
 * Seite für ein Ziel. `aspect` ist Breite durch Höhe des Inhalts, `imageWidth × imageHeight` seine Auflösung.
 *
 * - Feste Maße und Druck: Querformat nur, wenn das Ziel es zulässt (`upright` ist falsch) und `landscape` gesetzt ist.
 * - Ohne feste Maße: Größe des Inhalts, auf `longEdge` verkleinert (nie vergrößert), mindestens 1 px je Seite.
 * - Druck: Das Endformat ist auf ganze Pixel gerundet, der Beschnitt auch, die Datei ist Endformat plus zweimal
 *   Beschnitt. A4 hochkant: Endformat 2480 × 3508, Beschnitt 35, Datei 2550 × 3578.
 */
export function pageFor(target: Target, imageWidth: number, imageHeight: number, landscape: boolean): Page {
  const isLandscape = landscape && !target.upright;
  let width: number;
  let height: number;
  let bleed = 0;
  let trim: Rect;
  let dpi: number | null = null;

  if (target.print !== null) {
    const shortPx = Math.max(1, Math.round((target.print.short / MM_PER_INCH) * target.print.dpi));
    const longPx = Math.max(1, Math.round((target.print.long / MM_PER_INCH) * target.print.dpi));
    bleed = Math.max(0, Math.round((target.print.bleed / MM_PER_INCH) * target.print.dpi));
    const trimWidth = isLandscape ? longPx : shortPx;
    const trimHeight = isLandscape ? shortPx : longPx;
    width = trimWidth + 2 * bleed;
    height = trimHeight + 2 * bleed;
    trim = { x: bleed, y: bleed, width: trimWidth, height: trimHeight };
    dpi = target.print.dpi;
  } else if (target.size !== null) {
    const [shortPx, longPx] = target.size;
    width = Math.max(1, Math.round(isLandscape ? longPx : shortPx));
    height = Math.max(1, Math.round(isLandscape ? shortPx : longPx));
    trim = { x: 0, y: 0, width, height };
  } else {
    const srcW = Math.max(1, Math.round(imageWidth));
    const srcH = Math.max(1, Math.round(imageHeight));
    const maxEdge = Math.max(srcW, srcH);
    if (target.longEdge > 0 && maxEdge > target.longEdge) {
      const scale = target.longEdge / maxEdge;
      width = Math.max(1, Math.round(srcW * scale));
      height = Math.max(1, Math.round(srcH * scale));
    } else {
      width = srcW;
      height = srcH;
    }
    trim = { x: 0, y: 0, width, height };
  }

  const covered: Rect[] = [];
  if (target.covered.top > 0) {
    const topHeight = Math.round(trim.height * target.covered.top);
    if (topHeight > 0) covered.push({ x: trim.x, y: trim.y, width: trim.width, height: topHeight });
  }
  if (target.covered.bottom > 0) {
    const bottomHeight = Math.round(trim.height * target.covered.bottom);
    if (bottomHeight > 0) {
      covered.push({ x: trim.x, y: trim.y + trim.height - bottomHeight, width: trim.width, height: bottomHeight });
    }
  }

  return { width, height, bleed, trim, dpi, covered };
}

/** `fuellen`: Das Bild füllt die Seite samt Beschnitt, der Überstand fällt weg. `ganz`: alles zu sehen, Rand dunkel. */
export type FitMode = "fuellen" | "ganz";

/** Rand um das ganze Bild im Druck, Anteil der kurzen Seite des Endformats. Am Bildschirm ist er 0. */
export const PRINT_MARGIN = 0.04;

/**
 * Lage des Bildes auf der Seite. `fuellen` benutzt `makeStage` aus `tafeln/layout.ts` mit der ganzen Datei als Bühne.
 * `ganz` passt das Bild mittig in das Endformat (im Druck abzüglich `PRINT_MARGIN`), `rect` ist dann genau die Fläche
 * des Bildes, `zoom` und `center` wirken nicht.
 */
export function placePicture(
  page: Page,
  imageWidth: number,
  imageHeight: number,
  mode: FitMode,
  zoom: number,
  center: { cx: number; cy: number } | null,
): Stage {
  if (mode === "fuellen") {
    return makeStage({ x: 0, y: 0, width: page.width, height: page.height }, imageWidth, imageHeight, zoom, center);
  }
  const margin = page.dpi !== null ? Math.min(page.trim.width, page.trim.height) * PRINT_MARGIN : 0;
  const availableWidth = Math.max(1, page.trim.width - 2 * margin);
  const availableHeight = Math.max(1, page.trim.height - 2 * margin);
  const scale = Math.min(availableWidth / imageWidth, availableHeight / imageHeight);
  const width = imageWidth * scale;
  const height = imageHeight * scale;
  return {
    rect: {
      x: page.trim.x + (page.trim.width - width) / 2,
      y: page.trim.y + (page.trim.height - height) / 2,
      width,
      height,
    },
    scale,
    cx: imageWidth / 2,
    cy: imageHeight / 2,
  };
}

/** `gut` ab 200 dpi, `weich` ab 150 dpi, darunter `unscharf`. Am Bildschirm zählt die Vergrößerung. */
export type SharpnessLevel = "gut" | "weich" | "unscharf";

export interface Sharpness {
  level: SharpnessLevel;
  /** Wirkliche Auflösung im Druck, `null` am Bildschirm */
  dpi: number | null;
  /** Seitenpixel je Bildpixel, über 1 wird vergrößert */
  enlarged: number;
  /** Größte Druckgröße dieses Ausschnitts mit 200 dpi in cm (Breite, Höhe), auf halbe cm abgerundet, `null` am Bildschirm */
  largestCm: [number, number] | null;
}

/**
 * Wie scharf das Bild auf der Seite wird. Im Druck ist die wirkliche Auflösung `page.dpi / stage.scale`, höchstens
 * `page.dpi`. `largestCm` gilt für die sichtbare Bildfläche innerhalb des Endformats. Am Bildschirm gilt `gut` bis
 * 1,5-fache Vergrößerung, `weich` bis 2,5-fach.
 */
export function sharpness(page: Page, stage: Stage): Sharpness {
  const enlarged = stage.scale;
  if (page.dpi === null) {
    const level: SharpnessLevel =
      enlarged <= GOOD_SCREEN_SCALE ? "gut" : enlarged <= SOFT_SCREEN_SCALE ? "weich" : "unscharf";
    return { level, dpi: null, enlarged, largestCm: null };
  }

  const dpi = Math.min(page.dpi, page.dpi / stage.scale);
  const level: SharpnessLevel = dpi >= GOOD_PRINT_DPI ? "gut" : dpi >= SOFT_PRINT_DPI ? "weich" : "unscharf";

  const left = Math.max(stage.rect.x, page.trim.x);
  const top = Math.max(stage.rect.y, page.trim.y);
  const right = Math.min(stage.rect.x + stage.rect.width, page.trim.x + page.trim.width);
  const bottom = Math.min(stage.rect.y + stage.rect.height, page.trim.y + page.trim.height);
  const visibleImageWidth = Math.max(0, right - left) / stage.scale;
  const visibleImageHeight = Math.max(0, bottom - top) / stage.scale;
  // Winziger Aufschlag verhindert, dass Fließkommarundung exakte halbe cm nach unten drückt.
  const roundHalfDown = (cm: number) => Math.floor(cm * 2 + 1e-9) / 2;
  const largestCm: [number, number] = [
    roundHalfDown((visibleImageWidth / GOOD_PRINT_DPI) * CM_PER_INCH),
    roundHalfDown((visibleImageHeight / GOOD_PRINT_DPI) * CM_PER_INCH),
  ];

  return { level, dpi, enlarged, largestCm };
}

/** Faktor von der gedachten Bildschirmfläche auf Seitenpixel: kurze Seite des Endformats durch `shortUnits`. */
export const textScale = (page: Page, shortUnits: number): number => Math.min(page.trim.width, page.trim.height) / shortUnits;
