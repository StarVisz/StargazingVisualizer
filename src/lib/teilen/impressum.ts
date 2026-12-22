// Fußzeile geteilter Bilder: „© Name“ und die vollständige Quellenangabe. Die Lizenzen verlangen Urheber, Adresse der
// Quelle, Adresse der Lizenz und den Hinweis auf Änderungen. Deshalb wird hier nie etwas an den Quellen gekürzt: Wer
// zeichnet, fragt erst nach der Höhe und hält den Platz frei.

import { creditLines, type Use } from "../quellen";
import { CREAM, ellipsis, GREY, SANS } from "../tafeln/stil";

export interface ImprintStyle {
  copyrightSize: number;
  creditSize: number;
  creditColor?: string;
  /** Höchstens so viele Zeilen, bevor die Schrift kleiner wird */
  most?: number;
  /** Nie neben den Namen, in schmalen Spalten */
  stacked?: boolean;
}

export interface Imprint {
  /** Von der Oberkante der ersten bis unter die letzte Zeile, 0 ohne Text */
  height: number;
  /** `top` ist die Oberkante. */
  draw: (context: CanvasRenderingContext2D, left: number, top: number) => void;
}

/** Abstand zwischen zwei Quellenzeilen */
const LEADING = 3;
const GAP = 40;

/**
 * Setzt die Fußzeile in eine Breite. Passen die Quellen in höchstens zwei Zeilen neben den Namen, stehen sie rechts
 * daneben, sonst in voller Breite darunter. Nur der Name wird notfalls gekürzt.
 */
export function planImprint(
  context: CanvasRenderingContext2D,
  copyright: string,
  uses: Iterable<Use>,
  width: number,
  { copyrightSize, creditSize, creditColor = GREY, most = 3, stacked = false }: ImprintStyle,
): Imprint {
  const all = [...uses];
  const nameFont = `400 ${copyrightSize}px ${SANS}`;
  const creditFont = (size: number) => `400 ${size}px ${SANS}`;
  const measure = (text: string, size: number) => {
    context.font = creditFont(size);
    return context.measureText(text).width;
  };
  context.font = nameFont;
  const name = copyright ? ellipsis(context, copyright, width) : "";
  const used = name ? context.measureText(name).width + GAP : 0;

  const beside = creditLines(all, width - used, creditSize, measure, { most: 2 });
  const fits = !name || (!stacked && beside.lines.length <= 2 && beside.size >= creditSize - 1);
  const { size, lines } = name && fits ? beside : creditLines(all, width, creditSize, measure, { most });
  const step = size + LEADING;
  const credits = lines.length ? lines.length * step : 0;
  const nameHeight = name ? copyrightSize + LEADING : 0;
  const row = name !== "" && fits;
  const height = row ? Math.max(nameHeight, credits) : nameHeight + (name && credits ? LEADING : 0) + credits;

  const draw = (onto: CanvasRenderingContext2D, left: number, top: number) => {
    onto.save();
    onto.textBaseline = "alphabetic";
    onto.textAlign = "left";
    if (name) {
      onto.fillStyle = CREAM;
      onto.font = nameFont;
      onto.fillText(name, left, top + (row ? (height - nameHeight) / 2 : 0) + copyrightSize * 0.86);
    }
    onto.fillStyle = creditColor;
    onto.font = creditFont(size);
    // Ohne Namen stehen kurze Angaben rechts wie bisher, lange füllen die Zeile und beginnen links.
    const right = row || (!name && !stacked && lines.length === 1);
    onto.textAlign = right ? "right" : "left";
    const first = top + (row ? (height - credits) / 2 : height - credits) + size * 0.86;
    lines.forEach((line, index) => onto.fillText(line, right ? left + width : left, first + index * step));
    onto.restore();
  };
  return { height, draw };
}
