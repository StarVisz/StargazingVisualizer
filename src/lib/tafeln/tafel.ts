// Zeichnet eine ganze Tafel: Foto auf der Bühne, Einzeichnungen, Texte je Tafelart. Maße in Pixeln der Tafel.

import { duration, integer, shortDate } from "../format";
import type { Prepared } from "../labels/prepare";
import { DISTANCES, sourceOfObject, type Use, usesOfItems } from "../quellen";
import { type Imprint, type ImprintStyle, planImprint } from "../teilen/impressum";
import { type Annotations, drawAnnotations, drawGrid, planTools } from "./annotationen";
import type { FilterShare, InfoRow, NightLine } from "./inhalt";
import { type Format, type Kind, type Layout, layoutPanel, raiseText, type Sheet, type Stage, toPanel, VORLAGE_TEXT_LEFT } from "./layout";
import { CARD, CREAM, DIM, ellipsis, fitFont, GOLD, GREY, LINE, MONO, NIGHT, SANS, SERIF, spaced, wrap } from "./stil";

export interface PanelTexts {
  kind: string;
  /** Große Kennung, z. B. `IC 1805` */
  code: string;
  /** Name in Serifenschrift, z. B. `Herznebel` */
  name: string;
  /** Weitere Bezeichnungen */
  aliases: string;
  copyright: string;
}

export interface LegendRow {
  name: string;
  /** Kennung und weitere Bezeichnungen, wenn `name` ein Eigenname ist */
  code: string;
  kind: string;
  magnitude: string;
  size: string;
  distance: string;
}

export interface PanelContent {
  texts: PanelTexts;
  /** Katalogobjekt, aus dem Texte und Angaben stammen, für die Quellenzeile */
  object: { id: string; code: string } | null;
  /** Kurzangaben im Kopf (Vorlage, Seitenleiste) */
  facts: InfoRow[];
  /** Alle Angaben (Datenblatt) */
  info: InfoRow[];
  shares: FilterShare[];
  nights: NightLine[];
  steps: string[];
  /** Freitext des Nutzers, leer heißt aus */
  notes: string;
  /** Zusammenfassung der Belichtung, z. B. `6 h 12 min · 4 Nächte` */
  totals: string;
  /** Kurzzeile Technik für die Seitenleiste, z. B. `Seestar S30 Pro · 10 s · Gain 80` */
  setup: string;
  /** Weitere Objekte im Bild (Seitenleiste) */
  others: { code: string; name: string; kind: string }[];
  legend: LegendRow[];
  /** Position, Bildfeld und Objektzahl für den Kopf der Übersicht */
  summary: string;
  sections: { exposure: boolean; others: boolean; nights: boolean; steps: boolean };
}

type Picture = CanvasImageSource & { width: number; height: number };

/** Ein Stück einer Karte mit fester Höhe. */
interface Block {
  height: number;
  draw: (context: CanvasRenderingContext2D, x: number, y: number, width: number) => void;
}

interface Card {
  title: string;
  blocks: Block[];
}

const CARD_PAD = 26;
const CARD_GAP = 28;

const cardHeight = (card: Card) => CARD_PAD * 2 + 34 + card.blocks.reduce((sum, block) => sum + block.height, 0);

/** Etikett in Gold über einem Wert in Creme. */
function factBlock(row: InfoRow, valueSize = 20): Block {
  return {
    height: valueSize + 42,
    draw(context, x, y, width) {
      context.fillStyle = GOLD;
      context.font = `600 11px ${SANS}`;
      spaced(context, row.label.toUpperCase(), x, y + 13, 1.6);
      context.fillStyle = CREAM;
      context.font = `400 ${valueSize}px ${SANS}`;
      context.fillText(ellipsis(context, row.value, width), x, y + 18 + valueSize + 2);
    },
  };
}

/** Zwei Angaben nebeneinander. */
function factPairs(rows: InfoRow[], valueSize = 20): Block[] {
  const blocks: Block[] = [];
  for (let index = 0; index < rows.length; index += 2) {
    const left = factBlock(rows[index]!, valueSize);
    const right = rows[index + 1] ? factBlock(rows[index + 1]!, valueSize) : null;
    blocks.push({
      height: left.height,
      draw(context, x, y, width) {
        const half = (width - 20) / 2;
        left.draw(context, x, y, half);
        right?.draw(context, x + half + 20, y, half);
      },
    });
  }
  return blocks;
}

/** Breite Angaben (z. B. Filterliste) einzeln, kurze paarweise. */
function factGrid(rows: InfoRow[], wide: (row: InfoRow) => boolean, valueSize = 20): Block[] {
  const blocks: Block[] = [];
  let pending: InfoRow[] = [];
  for (const row of rows) {
    if (wide(row)) {
      blocks.push(...factPairs(pending, valueSize));
      pending = [];
      blocks.push(factBlock(row, valueSize));
    } else pending.push(row);
  }
  return [...blocks, ...factPairs(pending, valueSize)];
}

function barBlocks(shares: FilterShare[]): Block[] {
  return shares.slice(0, 4).map((share) => ({
    height: 40,
    draw(context, x, y, width) {
      context.fillStyle = CREAM;
      context.font = `400 16px ${SANS}`;
      context.textAlign = "left";
      context.fillText(share.label, x, y + 16);
      context.fillStyle = GREY;
      context.font = `400 14px ${MONO}`;
      context.textAlign = "right";
      context.fillText(`${duration(share.seconds)} · ${integer(share.count)} Aufn.`, x + width, y + 16);
      context.textAlign = "left";
      context.fillStyle = "rgb(236 230 218 / 12%)";
      context.fillRect(x, y + 25, width, 4);
      context.fillStyle = GOLD;
      context.fillRect(x, y + 25, Math.max(3, width * share.share), 4);
    },
  }));
}

function textBlock(context: CanvasRenderingContext2D, text: string, width: number, font: string, lineHeight: number, lines: number, color = CREAM): Block {
  context.font = font;
  const wrapped = wrap(context, text, width, lines);
  return {
    height: wrapped.length * lineHeight + 6,
    draw(ctx, x, y) {
      ctx.font = font;
      ctx.fillStyle = color;
      ctx.textAlign = "left";
      wrapped.forEach((line, index) => ctx.fillText(line, x, y + (index + 1) * lineHeight - 6));
    },
  };
}

function nightBlocks(nights: NightLine[], limit: number): Block[] {
  if (!nights.length) return [];
  const shown = nights.length > limit ? nights.slice(-(limit - 1)) : nights;
  const columns = (width: number) => [0, width * 0.3, width * 0.6, width - 54];
  const blocks: Block[] = [
    {
      height: 30,
      draw(context, x, y, width) {
        context.fillStyle = GOLD;
        context.font = `600 11px ${SANS}`;
        const [a, b, c, d] = columns(width);
        ["NACHT", "FILTER", "AUFNAHMEN", "MOND"].forEach((label, index) => spaced(context, label, x + [a, b, c, d][index]!, y + 14, 1.4));
        context.fillStyle = LINE;
        context.fillRect(x, y + 22, width, 1);
      },
    },
  ];
  if (nights.length > limit) {
    blocks.push({
      height: 28,
      draw(context, x, y) {
        context.fillStyle = DIM;
        context.font = `400 14px ${SANS}`;
        context.fillText(`${nights.length - shown.length} frühere Nächte nicht gezeigt`, x, y + 18);
      },
    });
  }
  for (const night of shown) {
    blocks.push({
      height: 28,
      draw(context, x, y, width) {
        const [a, b, c, d] = columns(width);
        context.fillStyle = CREAM;
        context.font = `400 15px ${SANS}`;
        context.fillText(shortDate(night.night), x + a!, y + 18);
        context.fillStyle = GREY;
        context.fillText(ellipsis(context, night.filters, c! - b! - 10), x + b!, y + 18);
        context.font = `400 14px ${MONO}`;
        context.fillText(night.frames, x + c!, y + 18);
        context.fillText(night.moon == null ? "–" : `${Math.round(night.moon * 100)} %`, x + d!, y + 18);
      },
    });
  }
  return blocks;
}

function drawCard(context: CanvasRenderingContext2D, card: Card, x: number, y: number, width: number, height: number): void {
  context.fillStyle = CARD;
  context.beginPath();
  context.roundRect(x, y, width, height, 6);
  context.fill();
  context.strokeStyle = "rgb(236 230 218 / 7%)";
  context.lineWidth = 1;
  context.stroke();
  context.fillStyle = GOLD;
  context.font = `600 13px ${SANS}`;
  context.textAlign = "left";
  spaced(context, card.title.toUpperCase(), x + CARD_PAD, y + CARD_PAD + 12, 2);
  let top = y + CARD_PAD + 34;
  for (const block of card.blocks) {
    block.draw(context, x + CARD_PAD, top, width - 2 * CARD_PAD);
    top += block.height;
  }
}

/** Karten des Datenblatts für eine Spaltenbreite. */
function datasheetCards(context: CanvasRenderingContext2D, content: PanelContent, width: number): Card[] {
  const inner = width - 2 * CARD_PAD;
  const of = (section: InfoRow["section"]) => content.info.filter((row) => row.section === section);
  const wide = (row: InfoRow) => ["filter", "naechte", "position", "geraet"].includes(row.key);
  const cards: Card[] = [];
  const objectRows = [...of("objekt"), ...of("himmel")];
  if (objectRows.length) cards.push({ title: "Objekt und Himmel", blocks: factGrid(objectRows, wide) });
  const exposure: Block[] = factGrid(of("aufnahme").filter((row) => row.key !== "filter"), wide);
  if (content.shares.length) exposure.push({ height: 10, draw() {} }, ...barBlocks(content.shares));
  if (content.sections.nights && content.nights.length > 1) exposure.push({ height: 14, draw() {} }, ...nightBlocks(content.nights, 10));
  if (exposure.length) cards.push({ title: "Aufnahme", blocks: exposure });
  const technique: Block[] = factGrid(of("technik").filter((row) => row.key !== "programm"), wide);
  if (content.sections.steps && content.steps.length) {
    const program = content.info.find((row) => row.key === "programm")?.value;
    const label = (program ? `Bearbeitung in ${program}` : "Bearbeitung").toUpperCase();
    technique.push(
      {
        height: 24,
        draw(ctx, x, y) {
          ctx.fillStyle = GOLD;
          ctx.font = `600 11px ${SANS}`;
          spaced(ctx, label, x, y + 13, 1.6);
        },
      },
      textBlock(context, content.steps.join(" · "), inner, `400 18px ${SANS}`, 26, 5),
    );
  }
  if (technique.length) cards.push({ title: "Technik und Bild", blocks: technique });
  if (content.notes.trim()) cards.push({ title: "Notizen", blocks: [textBlock(context, content.notes.trim(), inner, `400 17px ${SANS}`, 26, 8)] });
  return cards;
}

function legendHeight(rows: number): number {
  return CARD_PAD * 2 + 34 + 34 + rows * 46;
}

/** Raster samt Spaltenhöhe für Datenblatt und Übersicht. */
export function planPanel(
  context: CanvasRenderingContext2D,
  kind: Kind,
  format: Format,
  aspect: number,
  content: PanelContent,
  sheet: Sheet | null = null,
  /** Objekte, die einen Namen, Umriss oder Kreis bekommen könnten. Ihre Quellen brauchen Platz in der Fußzeile. */
  markable: Prepared[] = [],
): Layout {
  const first = layoutPanel(kind, format, aspect, 0, sheet);
  if (kind === "vorlage" && format === "4:5") {
    const uses = new Set([...textUses(kind, format, content), ...usesOfItems(markable)]);
    const foot = planImprint(context, content.texts.copyright, uses, first.width - 2 * TALL_INSET, TALL_FOOT);
    return raiseText(first, Math.max(0, foot.height - TALL_ROOM));
  }
  if (kind === "uebersicht") return layoutPanel(kind, format, aspect, legendHeight(content.legend.length));
  if (kind !== "datenblatt" || !first.column) return first;
  const wideImage = aspect >= 1;
  const width = wideImage ? (first.column.width - 2 * CARD_GAP) / 3 : first.column.width;
  const cards = datasheetCards(context, content, width);
  const heights = cards.map(cardHeight);
  const height = wideImage
    ? Math.max(0, ...heights.slice(0, 3)) + (heights.length > 3 ? CARD_GAP + heights[3]! : 0)
    : heights.reduce((sum, value) => sum + value, 0) + CARD_GAP * Math.max(0, cards.length - 1);
  return layoutPanel(kind, format, aspect, height);
}

/** Angaben der Kopfdaten, die aus dem Objektkatalog kommen. Das Sternbild folgt allein aus der Lage. */
const OBJECT_FACTS = ["art", "helligkeit", "groesse", "position"];

/** Angaben, die die Tafelart wirklich zeigt. */
function shownFacts(kind: Kind, format: Format, content: PanelContent): InfoRow[] {
  if (kind === "datenblatt") return content.info;
  if (kind === "seitenleiste") return content.facts.slice(0, 8);
  if (kind === "vorlage") return format === "4:5" ? content.facts.filter((fact) => fact.key !== "sternbild") : content.facts.slice(0, 6);
  return [];
}

/** Quellen der Texte und Angaben neben dem Bild. */
function textUses(kind: Kind, format: Format, content: PanelContent): Use[] {
  const { object, texts } = content;
  const facts = shownFacts(kind, format, content);
  const uses: Use[] = [];
  const named = [texts.name, texts.code, ...(kind === "uebersicht" ? [] : [texts.kind, texts.aliases])].some((text) => text.trim());
  if (object && (named || facts.some((fact) => OBJECT_FACTS.includes(fact.key)))) uses.push(sourceOfObject(object));
  if (facts.some((fact) => fact.key === "entfernung")) uses.push(DISTANCES);
  if (kind === "uebersicht" && content.legend.some((row) => row.distance !== "–")) uses.push(DISTANCES);
  return uses;
}

const FOOT: ImprintStyle = { copyrightSize: 16, creditSize: 13 };
const COLUMN_FOOT: ImprintStyle = { ...FOOT, most: 5 };
const TALL_FOOT: ImprintStyle = { copyrightSize: 18, creditSize: 13 };
/** Hier liegt der Text über dem Foto. Grau wäre auf einem hellen Nebel nicht zu lesen. */
const WIDE_FOOT: ImprintStyle = { ...FOOT, creditColor: "rgb(236 230 218 / 88%)", most: 6, stacked: true };

/** Hochkant-Vorlage: Oberkante der Fußzeile und wie hoch sie werden darf, ohne dass der Text nach oben rückt. */
const TALL_TOP = 1288;
const TALL_ROOM = 41;
const TALL_INSET = 72;

/** Linie und Fußzeile am unteren Rand. `foot` ist schon gesetzt, damit die Spalte darüber ihren Platz kennt. */
function drawFooter(context: CanvasRenderingContext2D, layout: Layout, left: number, right: number, foot: Imprint): void {
  const top = layout.height - FOOT_MARGIN - foot.height;
  context.fillStyle = LINE;
  context.fillRect(left, top - 14, right - left, 1);
  foot.draw(context, left, top);
}
const FOOT_MARGIN = 22;

function drawVorlage(context: CanvasRenderingContext2D, format: Format, layout: Layout, content: PanelContent, uses: Set<Use>): void {
  const { width } = layout;
  const { texts } = content;
  if (format === "4:5") {
    const x = TALL_INSET;
    context.fillStyle = GOLD;
    context.font = `560 17px ${SANS}`;
    spaced(context, texts.kind, x, 1062, 2.6);
    context.fillStyle = CREAM;
    fitFont(context, texts.name, (size) => `400 ${size}px ${SERIF}`, 84, 40, width - 2 * x);
    context.fillText(ellipsis(context, texts.name, width - 2 * x), x - 2, 1146);
    context.font = `400 28px ${MONO}`;
    context.fillText(ellipsis(context, [texts.code, texts.aliases].filter(Boolean).join(" · "), width - 2 * x), x, 1200);
    context.fillStyle = GREY;
    context.font = `400 23px ${SANS}`;
    const values = content.facts
      .filter((fact) => fact.key !== "sternbild")
      .map((fact) =>
        fact.key === "entfernung" ? fact.value.replace("Lj", "Lichtjahre") : fact.key === "belichtung" ? `${fact.value} Belichtung` : fact.value,
      );
    context.fillText(ellipsis(context, values.join(" · "), width - 2 * x), x, 1246);
    context.fillStyle = LINE;
    context.fillRect(x, 1276, width - 2 * x, 1);
    planImprint(context, texts.copyright, uses, width - 2 * x, TALL_FOOT).draw(context, x, TALL_TOP);
    return;
  }

  const x = VORLAGE_TEXT_LEFT;
  context.fillStyle = GOLD;
  context.font = `560 16px ${SANS}`;
  spaced(context, texts.kind, x, 132, 2.4);
  context.fillStyle = CREAM;
  fitFont(context, texts.code, (size) => `600 ${size}px ${SANS}`, 110, 48, width - x - 60);
  context.fillText(ellipsis(context, texts.code, width - x - 60), x - 4, 262);
  fitFont(context, texts.name, (size) => `400 ${size}px ${SERIF}`, 54, 30, width - x - 60);
  context.fillText(ellipsis(context, texts.name, width - x - 60), x, 334);
  context.fillStyle = GREY;
  context.font = `400 18px ${MONO}`;
  context.fillText(ellipsis(context, texts.aliases, width - x - 60), x, 374);
  context.fillStyle = GOLD;
  context.fillRect(x, 402, 48, 3);
  context.fillStyle = LINE;
  context.fillRect(x + 48, 403, width - x - 48 - 64, 1);
  content.facts.slice(0, 6).forEach((fact, index) => {
    const fx = x + (index % 2) * 250;
    const fy = 444 + Math.floor(index / 2) * 82;
    context.fillStyle = GOLD;
    context.font = `600 13px ${SANS}`;
    spaced(context, fact.label.toUpperCase(), fx, fy, 2);
    context.fillStyle = CREAM;
    context.font = `400 26px ${SANS}`;
    context.fillText(ellipsis(context, fact.value, 236), fx, fy + 34);
  });
  const foot = planImprint(context, texts.copyright, uses, width - x - 60, WIDE_FOOT);
  foot.draw(context, x, 1068 - foot.height);
}

/** Kopf aus Art, Kennung, Name und weiteren Bezeichnungen in einer Spalte; gibt die nächste freie Zeile zurück. */
function drawColumnHead(context: CanvasRenderingContext2D, texts: PanelTexts, x: number, y: number, width: number): number {
  context.textAlign = "left";
  context.fillStyle = GOLD;
  context.font = `560 15px ${SANS}`;
  spaced(context, texts.kind, x, y + 22, 2.2);
  let top = y + 22;
  if (texts.code) {
    context.fillStyle = CREAM;
    const size = fitFont(context, texts.code, (value) => `600 ${value}px ${SANS}`, 72, 36, width);
    top += size + 12;
    context.fillText(texts.code, x - 3, top);
  }
  if (texts.name) {
    context.fillStyle = CREAM;
    const size = fitFont(context, texts.name, (value) => `400 ${value}px ${SERIF}`, 44, 26, width);
    top += size + 14;
    context.fillText(texts.name, x, top);
  }
  if (texts.aliases) {
    context.fillStyle = GREY;
    context.font = `400 15px ${MONO}`;
    top += 32;
    context.fillText(ellipsis(context, texts.aliases, width), x, top);
  }
  top += 26;
  context.fillStyle = GOLD;
  context.fillRect(x, top, 48, 3);
  context.fillStyle = LINE;
  context.fillRect(x + 48, top + 1, width - 48, 1);
  return top + 30;
}

function sectionTitle(context: CanvasRenderingContext2D, title: string, x: number, y: number, width: number): number {
  context.fillStyle = GOLD;
  context.font = `600 12px ${SANS}`;
  spaced(context, title.toUpperCase(), x, y + 12, 2);
  context.fillStyle = LINE;
  const used = context.measureText(title.toUpperCase()).width + title.length * 2 + 14;
  context.fillRect(x + used, y + 8, Math.max(0, width - used), 1);
  return y + 34;
}

/** Objekte des Bildfelds, die in der Liste der Seitenleiste stehen. */
function listedItems({ others }: Pick<PanelContent, "others">, items: Prepared[]): Prepared[] {
  const codes = new Set(others.map((other) => other.code));
  return items.filter((item) => "object" in item.source && codes.has(item.source.object.code));
}

function drawSidebar(context: CanvasRenderingContext2D, layout: Layout, content: PanelContent, items: Prepared[], uses: Set<Use>): void {
  const column = layout.column!;
  const { x, width } = column;
  // Die Liste „Im Bildfeld“ bringt eigene Quellen mit. Platz ist für alle, die dort stehen könnten.
  const listable = content.sections.others ? listedItems(content, items) : [];
  const most = planImprint(context, content.texts.copyright, new Set([...uses, ...usesOfItems(listable)]), width, COLUMN_FOOT);
  const bottom = layout.height - FOOT_MARGIN - most.height - 24;
  let y = drawColumnHead(context, content.texts, x, column.y, width);

  for (const block of factPairs(content.facts.slice(0, 8))) {
    if (y + block.height > bottom) break;
    block.draw(context, x, y, width);
    y += block.height;
  }

  if (content.sections.exposure && (content.totals || content.shares.length)) {
    const blocks: Block[] = [];
    if (content.totals) {
      blocks.push({
        height: 36,
        draw(ctx, bx, by, bw) {
          ctx.fillStyle = CREAM;
          ctx.font = `500 22px ${SANS}`;
          ctx.fillText(ellipsis(ctx, content.totals, bw), bx, by + 22);
        },
      });
    }
    if (content.shares.length > 1) blocks.push(...barBlocks(content.shares));
    if (content.setup) {
      blocks.push({
        height: 30,
        draw(ctx, bx, by, bw) {
          ctx.fillStyle = GREY;
          ctx.font = `400 15px ${SANS}`;
          ctx.fillText(ellipsis(ctx, content.setup, bw), bx, by + 20);
        },
      });
    }
    const needed = 46 + blocks.reduce((sum, block) => sum + block.height, 0);
    if (y + needed <= bottom) {
      y = sectionTitle(context, "Aufnahme", x, y + 12, width);
      for (const block of blocks) {
        block.draw(context, x, y, width);
        y += block.height;
      }
    }
  }

  if (content.sections.others && content.others.length && y + 46 + 2 * 32 <= bottom) {
    y = sectionTitle(context, "Im Bildfeld", x, y + 12, width);
    for (const other of content.others) {
      if (y + 32 > bottom) break;
      for (const use of usesOfItems(listedItems({ others: [other] }, items))) uses.add(use);
      context.fillStyle = GOLD;
      context.font = `500 14px ${MONO}`;
      context.textAlign = "left";
      context.fillText(other.code, x, y + 20);
      const codeWidth = Math.max(110, context.measureText(other.code).width + 16);
      context.fillStyle = CREAM;
      context.font = `400 17px ${SANS}`;
      const name = other.name || other.kind;
      context.fillText(ellipsis(context, name, width - codeWidth - 8), x + codeWidth, y + 20);
      if (other.name) {
        const room = width - codeWidth - context.measureText(name).width - 24;
        context.fillStyle = GREY;
        context.font = `400 13px ${SANS}`;
        context.textAlign = "right";
        if (room > context.measureText(other.kind).width) context.fillText(other.kind, x + width, y + 20);
        context.textAlign = "left";
      }
      y += 32;
    }
  }
  drawFooter(context, layout, x, x + width, planImprint(context, content.texts.copyright, uses, width, COLUMN_FOOT));
}

function drawDatasheet(context: CanvasRenderingContext2D, layout: Layout, content: PanelContent, uses: Set<Use>): void {
  const { texts } = content;
  const left = 56;
  const right = layout.width - 56;
  context.textAlign = "left";
  context.fillStyle = GOLD;
  context.font = `560 15px ${SANS}`;
  spaced(context, texts.kind, left, 80, 2.4);
  context.fillStyle = CREAM;
  const title = texts.name || texts.code;
  fitFont(context, title, (size) => `400 ${size}px ${SERIF}`, 60, 34, 1080);
  context.fillText(title, left - 2, 148);
  context.fillStyle = GREY;
  context.font = `400 18px ${MONO}`;
  context.fillText(ellipsis(context, [texts.name ? texts.code : "", texts.aliases].filter(Boolean).join(" · "), 1080), left, 184);
  if (content.totals) {
    const [main, ...rest] = content.totals.split(" · ");
    context.textAlign = "right";
    context.fillStyle = CREAM;
    context.font = `600 40px ${SANS}`;
    context.fillText(main!, right, 128);
    context.fillStyle = GREY;
    context.font = `400 17px ${SANS}`;
    context.fillText(rest.join(" · "), right, 164);
    context.textAlign = "left";
  }
  context.fillStyle = GOLD;
  context.fillRect(left, 200, 48, 3);
  context.fillStyle = LINE;
  context.fillRect(left + 48, 201, right - left - 48, 1);

  const column = layout.column!;
  const wideImage = column.y > layout.stage.y;
  const width = wideImage ? (column.width - 2 * CARD_GAP) / 3 : column.width;
  const cards = datasheetCards(context, content, width);
  if (wideImage) {
    const top = Math.max(...cards.slice(0, 3).map(cardHeight), 0);
    cards.forEach((card, index) => {
      if (index < 3) drawCard(context, card, column.x + index * (width + CARD_GAP), column.y, width, top);
      else drawCard(context, card, column.x, column.y + top + CARD_GAP, column.width, cardHeight(card));
    });
  } else {
    let y = column.y;
    for (const card of cards) {
      const height = cardHeight(card);
      drawCard(context, card, column.x, y, width, height);
      y += height + CARD_GAP;
    }
  }
  drawFooter(context, layout, left, right, planImprint(context, texts.copyright, uses, right - left, FOOT));
}

function drawOverview(context: CanvasRenderingContext2D, layout: Layout, content: PanelContent, uses: Set<Use>): void {
  const { texts } = content;
  const left = 44;
  const right = layout.width - 44;
  context.textAlign = "left";
  context.fillStyle = GOLD;
  context.font = `600 13px ${SANS}`;
  spaced(context, "ÜBERSICHT", left, 58, 2.4);
  context.fillStyle = CREAM;
  const title = texts.name || texts.code;
  const size = fitFont(context, title, (value) => `400 ${value}px ${SERIF}`, 44, 28, layout.width * 0.45);
  context.fillText(title, left - 2, 66 + size);
  const titleWidth = context.measureText(title).width;
  if (texts.name && texts.code) {
    context.fillStyle = GREY;
    context.font = `400 18px ${MONO}`;
    context.fillText(texts.code, left + titleWidth + 18, 66 + size);
  }
  context.fillStyle = GREY;
  context.font = `400 15px ${MONO}`;
  context.textAlign = "right";
  context.fillText(ellipsis(context, content.summary, right - left - titleWidth - 260), right, 66 + size);
  context.textAlign = "left";
  context.fillStyle = GOLD;
  context.fillRect(left, 128, 48, 3);
  context.fillStyle = LINE;
  context.fillRect(left + 48, 129, right - left - 48, 1);

  const column = layout.column!;
  const height = legendHeight(content.legend.length);
  const card: Card = { title: `Objekte im Bild (${content.legend.length})`, blocks: [] };
  drawCard(context, card, column.x, column.y, column.width, height);
  const x = column.x + CARD_PAD;
  const width = column.width - 2 * CARD_PAD;
  // Spalten: Nummer, Objekt, Art, Helligkeit, Größe, Entfernung
  const cols = [0, 36, 262, 404, 462, 580].map((value) => (value * width) / 668);
  let y = column.y + CARD_PAD + 34;
  context.fillStyle = GOLD;
  context.font = `600 11px ${SANS}`;
  ["#", "OBJEKT", "ART", "MAG", "GRÖSSE", "LJ"].forEach((label, index) => spaced(context, label, x + cols[index]!, y + 14, 1.4));
  context.fillStyle = LINE;
  context.fillRect(x, y + 24, width, 1);
  y += 34;
  content.legend.forEach((row, index) => {
    context.fillStyle = GOLD;
    context.font = `600 15px ${SANS}`;
    context.fillText(String(index + 1), x + cols[0]!, y + 19);
    context.fillStyle = CREAM;
    context.font = `500 16px ${SANS}`;
    context.fillText(ellipsis(context, row.name, cols[2]! - cols[1]! - 12), x + cols[1]!, y + 19);
    if (row.code) {
      context.fillStyle = DIM;
      context.font = `400 12px ${MONO}`;
      context.fillText(ellipsis(context, row.code, cols[2]! - cols[1]! - 12), x + cols[1]!, y + 37);
    }
    context.fillStyle = GREY;
    context.font = `400 14px ${SANS}`;
    context.fillText(ellipsis(context, row.kind, cols[3]! - cols[2]! - 10), x + cols[2]!, y + 19);
    context.font = `400 13px ${MONO}`;
    context.fillText(row.magnitude, x + cols[3]!, y + 19);
    context.fillText(ellipsis(context, row.size, cols[5]! - cols[4]! - 8), x + cols[4]!, y + 19);
    context.fillText(ellipsis(context, row.distance, width - cols[5]!), x + cols[5]!, y + 19);
    context.fillStyle = "rgb(236 230 218 / 8%)";
    context.fillRect(x, y + 45, width, 1);
    y += 46;
  });
  drawFooter(context, layout, left, right, planImprint(context, texts.copyright, uses, right - left, FOOT));
}

/**
 * Zeichnet die ganze Tafel in `context`, dessen Canvas schon `layout.width × layout.height` groß ist. Gibt die Quellen
 * zurück, deren Daten darauf stehen.
 */
export function drawPanel(
  context: CanvasRenderingContext2D,
  kind: Kind,
  format: Format,
  layout: Layout,
  stage: Stage,
  picture: Picture,
  content: PanelContent,
  annotations: Annotations,
): Use[] {
  context.save();
  context.fillStyle = NIGHT;
  context.fillRect(0, 0, layout.width, layout.height);
  context.textBaseline = "alphabetic";
  context.textAlign = "left";

  const rect = stage.rect;
  context.save();
  context.beginPath();
  context.rect(rect.x, rect.y, rect.width, rect.height);
  context.clip();
  context.fillRect(rect.x, rect.y, rect.width, rect.height);
  const [left, top] = toPanel(stage, 0, 0);
  context.imageSmoothingQuality = "high";
  context.drawImage(picture, left, top, picture.width * stage.scale, picture.height * stage.scale);
  context.restore();

  const tools = planTools(layout, stage, annotations);
  if (annotations.grid && annotations.wcs) drawGrid(context, stage, annotations.wcs, layout.blocked, tools, layout.safe);

  if (kind === "vorlage") {
    // Der Verlauf hängt am Text: hochkant beginnt er ein Stück darüber und ist an seiner Oberkante schon dunkel.
    const from = 783 + (layout.shift ?? 0);
    const until = rect.y + rect.height;
    const shade =
      format === "4:5"
        ? context.createLinearGradient(0, from, 0, until)
        : context.createLinearGradient(layout.width * 0.55, 0, rect.x + rect.width, 0);
    shade.addColorStop(0, "rgb(8 10 17 / 0%)");
    shade.addColorStop(format === "4:5" ? Math.min(1, 283 / (until - from)) : 0.45, format === "4:5" ? "rgb(8 10 17 / 72%)" : "rgb(8 10 17 / 55%)");
    shade.addColorStop(1, format === "4:5" ? "rgb(8 10 17 / 92%)" : "rgb(8 10 17 / 78%)");
    context.fillStyle = shade;
    context.fillRect(rect.x, rect.y, rect.width, rect.height);
  } else {
    context.strokeStyle = "rgb(236 230 218 / 14%)";
    context.lineWidth = 1;
    context.strokeRect(rect.x - 0.5, rect.y - 0.5, rect.width + 1, rect.height + 1);
  }

  const shown = drawAnnotations(context, layout, stage, annotations, tools);

  const uses = new Set<Use>([...textUses(kind, format, content), ...usesOfItems(shown)]);
  if (kind === "vorlage") {
    context.translate(0, layout.shift ?? 0);
    drawVorlage(context, format, layout, content, uses);
  }
  else if (kind === "seitenleiste") drawSidebar(context, layout, content, annotations.items, uses);
  else if (kind === "datenblatt") drawDatasheet(context, layout, content, uses);
  else drawOverview(context, layout, content, uses);
  context.restore();
  return [...uses];
}
