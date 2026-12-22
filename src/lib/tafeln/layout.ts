// Tafelarten und ihr Raster. Alle Maße in Pixeln der fertigen Tafel. Das Foto liegt immer auf einer Bühne, die es
// ganz ausfüllt (kein schwarzer Rand); passende Formate richten die Bühne nach dem Seitenverhältnis des Fotos.

import type { Rect } from "../himmelsraster";

export type Kind = "vorlage" | "seitenleiste" | "datenblatt" | "uebersicht";
export type Format = "16:9" | "4:5" | "passend";

export const KINDS: [Kind, string, string][] = [
  ["vorlage", "Vorlage", "Text über dem Bild, groß und auch am Handy lesbar"],
  ["seitenleiste", "Seitenleiste", "Bild unverdeckt, Angaben in einer Spalte daneben"],
  ["datenblatt", "Datenblatt", "Alle Angaben: Objekt, Aufnahme, Nächte, Technik, Bearbeitung"],
  ["uebersicht", "Übersicht", "Alle Objekte im Bild nummeriert, mit Legende"],
];

/** Welche Formate eine Tafelart kennt, das erste ist der Vorschlag für Querformat. */
export const FORMATS: Record<Kind, Format[]> = {
  vorlage: ["16:9", "4:5"],
  seitenleiste: ["16:9", "passend"],
  datenblatt: ["passend"],
  uebersicht: ["passend"],
};

/** Bildausschnitt auf der Bühne: Bildpunkt (`cx`, `cy`) liegt in der Mitte, `scale` Tafelpixel je Bildpixel. */
export interface Stage {
  rect: Rect;
  scale: number;
  cx: number;
  cy: number;
}

export interface Layout {
  width: number;
  height: number;
  /** Fläche des Fotos */
  stage: Rect;
  /** Flächen, in die keine Namen, Kreise oder Werkzeuge dürfen (Text über dem Bild) */
  blocked: Rect[];
  /** Spalte oder Fläche für Angaben, sofern die Tafelart eine hat */
  column: Rect | null;
  /** So weit rückt der Text der Vorlage gegenüber ihrem festen Raster nach unten */
  shift?: number;
  /** Nur hier stehen Namen, Gitterwerte, Kreise, Kompass und Maßstab. Ohne Angabe auf der ganzen Bühne */
  safe?: Rect;
}

/** Exportseite für die Vorlage, alle Maße in Tafelpixeln. */
export interface Sheet {
  width: number;
  height: number;
  /** Beschnitt je Seite: So weit ragt das Foto über die Tafel hinaus */
  bleed: number;
  /** Höhe der Streifen, die Uhr oder Knöpfe verdecken */
  top: number;
  bottom: number;
  /** Abstand der Schrift zur Schnittkante, 0 am Bildschirm */
  margin: number;
}

export const VORLAGE_TEXT_LEFT = 1376;
const MARGIN = 32;
const SIDE_WIDTH = 480;

/** Faktor, mit dem das Bild die Fläche gerade ganz füllt. */
export function coverScale(rect: Rect, imageWidth: number, imageHeight: number): number {
  return Math.max(rect.width / imageWidth, rect.height / imageHeight);
}

/** Bühne mit Zoom (1 = gerade füllend) und gewünschter Mitte, so begrenzt, dass kein leerer Rand entsteht. */
export function makeStage(
  rect: Rect,
  imageWidth: number,
  imageHeight: number,
  zoom: number,
  center: { cx: number; cy: number } | null,
): Stage {
  const scale = coverScale(rect, imageWidth, imageHeight) * Math.max(1, zoom);
  const halfW = rect.width / scale / 2;
  const halfH = rect.height / scale / 2;
  const cx = center?.cx ?? imageWidth / 2;
  const cy = center?.cy ?? imageHeight / 2;
  return {
    rect,
    scale,
    cx: Math.min(Math.max(cx, halfW), imageWidth - halfW),
    cy: Math.min(Math.max(cy, halfH), imageHeight - halfH),
  };
}

/** Bildpunkt auf der Tafel. */
export function toPanel(stage: Stage, x: number, y: number): [number, number] {
  return [
    stage.rect.x + stage.rect.width / 2 + (x - stage.cx) * stage.scale,
    stage.rect.y + stage.rect.height / 2 + (y - stage.cy) * stage.scale,
  ];
}

/** Liegt der Kasten (links, oben, rechts, unten) ganz in der Fläche? */
export const insideRect = (box: [number, number, number, number], rect: Rect) =>
  box[0] >= rect.x && box[1] >= rect.y && box[2] <= rect.x + rect.width && box[3] <= rect.y + rect.height;

export const overlapsRect = (box: [number, number, number, number], rect: Rect) =>
  box[0] < rect.x + rect.width && box[2] > rect.x && box[1] < rect.y + rect.height && box[3] > rect.y;

/** Vorschlag für das Format: hohe Bilder bekommen die passende Seitenleiste. */
export function defaultFormat(kind: Kind, aspect: number): Format {
  if (kind === "seitenleiste") return aspect < 1.2 ? "passend" : "16:9";
  return FORMATS[kind][0]!;
}

const clamp = (value: number, low: number, high: number) => Math.min(Math.max(value, low), high);

/** Vorlage auf einer Exportseite: hochkant steht der Text unten (über verdeckten Streifen), quer mittig rechts. */
function layoutSheet(format: Format, { width, height, bleed, top, bottom, margin }: Sheet): Layout {
  const stage = { x: -bleed, y: -bleed, width: width + 2 * bleed, height: height + 2 * bleed };
  const right = width + bleed;
  const shift = format === "4:5" ? height - 1350 - bottom : (height - 1080) / 2;
  const text =
    format === "4:5"
      ? { x: -bleed, y: 1000 + shift, width: stage.width, height: height + bleed - 1000 - shift }
      : { x: VORLAGE_TEXT_LEFT - 40, y: -bleed, width: right - VORLAGE_TEXT_LEFT + 40, height: stage.height };
  const covered = top > 0 ? [{ x: -bleed, y: -bleed, width: stage.width, height: top + bleed }] : [];
  const safe = { x: margin, y: margin, width: width - 2 * margin, height: height - 2 * margin };
  return { width, height, stage, blocked: [text, ...covered], column: null, shift, safe };
}

/** Rückt das Textfeld der hochkanten Vorlage um `by` nach oben, damit die Fußzeile darunter Platz hat. */
export function raiseText(layout: Layout, by: number): Layout {
  const [text, ...others] = layout.blocked;
  if (by <= 0 || !text) return layout;
  return { ...layout, shift: (layout.shift ?? 0) - by, blocked: [{ ...text, y: text.y - by, height: text.height + by }, ...others] };
}

/**
 * Raster einer Tafel. `sheet` gilt nur für die Vorlage. `aspect` ist Breite durch Höhe des Fotos. `columnHeight` ist die Höhe, die Angaben neben oder
 * unter dem Bild brauchen (Datenblatt, Übersicht); die Tafel wächst mit.
 */
export function layoutPanel(kind: Kind, format: Format, aspect: number, columnHeight = 0, sheet: Sheet | null = null): Layout {
  if (kind === "vorlage" && sheet) return layoutSheet(format, sheet);
  if (kind === "vorlage") {
    if (format === "4:5") {
      const width = 1080;
      const height = 1350;
      return {
        width,
        height,
        stage: { x: 0, y: 0, width, height },
        blocked: [{ x: 0, y: 1000, width, height: height - 1000 }],
        column: null,
      };
    }
    const width = 1920;
    const height = 1080;
    return {
      width,
      height,
      stage: { x: 0, y: 0, width, height },
      blocked: [{ x: VORLAGE_TEXT_LEFT - 40, y: 0, width: width - VORLAGE_TEXT_LEFT + 40, height }],
      column: null,
    };
  }

  if (kind === "seitenleiste") {
    const stageHeight = format === "16:9" ? 1080 - 2 * MARGIN : 1136;
    const stageWidth = format === "16:9" ? 1288 : Math.round(clamp(stageHeight * aspect, 560, 2000));
    const columnX = MARGIN + stageWidth + 64;
    const width = format === "16:9" ? 1920 : columnX + SIDE_WIDTH + 44;
    const height = stageHeight + 2 * MARGIN;
    const stage = { x: MARGIN, y: MARGIN, width: stageWidth, height: stageHeight };
    return {
      width,
      height,
      stage,
      blocked: [],
      column: { x: columnX, y: 48, width: SIDE_WIDTH, height: height - 96 },
    };
  }

  if (kind === "datenblatt") {
    const width = 1800;
    const inner = width - 2 * 56;
    const top = 232;
    if (aspect >= 1) {
      const stage = { x: 56, y: top, width: inner, height: Math.round(clamp(inner / aspect, 640, 1300)) };
      const columnY = stage.y + stage.height + 36;
      return {
        width,
        height: columnY + columnHeight + 96,
        stage,
        blocked: [],
        column: { x: 56, y: columnY, width: inner, height: columnHeight },
      };
    }
    const stageHeight = 1400;
    const stageWidth = Math.round(clamp(stageHeight * aspect, 600, 1000));
    const stage = { x: 56, y: top, width: stageWidth, height: stageHeight };
    const column = { x: 56 + stageWidth + 36, y: top, width: inner - stageWidth - 36, height: columnHeight };
    return {
      width,
      height: top + Math.max(stageHeight, columnHeight) + 96,
      stage,
      blocked: [],
      column,
    };
  }

  // Übersicht: Bild links, Legende rechts.
  const top = 148;
  const stageHeight = aspect >= 1.1 ? Math.round(clamp(1560 / aspect, 760, 1300)) : 1500;
  const stageWidth = aspect >= 1.1 ? Math.round(stageHeight * aspect > 1560 ? 1560 : stageHeight * aspect) : Math.round(clamp(stageHeight * aspect, 700, 1300));
  const stage = { x: 44, y: top, width: stageWidth, height: stageHeight };
  const column = { x: 44 + stageWidth + 32, y: top, width: 724, height: Math.max(stageHeight, columnHeight) };
  return {
    width: column.x + column.width + 44,
    height: top + column.height + 84,
    stage,
    blocked: [],
    column,
  };
}
