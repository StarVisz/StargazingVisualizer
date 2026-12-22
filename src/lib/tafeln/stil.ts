// Farben, Schriften und Textwerkzeuge der Tafeln, abgenommen an den Herznebel-Vorlagen des Nutzers.

export const NIGHT = "#080a11";
export const CARD = "#0d1018";
export const GOLD = "#d2ae6d";
export const GOLD_SOFT = "rgb(210 174 109 / 85%)";
export const CREAM = "#ece6da";
export const GREY = "#949ead";
export const DIM = "#6b7483";
export const LINE = "rgb(236 230 218 / 22%)";
export const SANS = '"Inter Variable", "Segoe UI", sans-serif';
export const SERIF = '"Source Serif 4 Variable", Georgia, serif';
export const MONO = '"JetBrains Mono Variable", Consolas, monospace';

export async function loadPanelFonts(): Promise<void> {
  await Promise.all(
    [`600 110px ${SANS}`, `500 16px ${SANS}`, `400 56px ${SERIF}`, `400 18px ${MONO}`].map((font) => document.fonts.load(font)),
  );
}

/** Gesperrter Text (Etiketten in Gold). */
export function spaced(context: CanvasRenderingContext2D, text: string, x: number, y: number, spacing: number): void {
  context.letterSpacing = `${spacing}px`;
  context.fillText(text, x, y);
  context.letterSpacing = "0px";
}

/** Setzt die größte Schrift aus `size` abwärts (Schritt 2), mit der `text` in `width` passt. */
export function fitFont(
  context: CanvasRenderingContext2D,
  text: string,
  font: (size: number) => string,
  size: number,
  minimum: number,
  width: number,
): number {
  let current = size;
  context.font = font(current);
  while (current > minimum && context.measureText(text).width > width) {
    current -= 2;
    context.font = font(current);
  }
  return current;
}

/** Kürzt mit `…`, bis der Text in `width` passt (Schrift muss gesetzt sein). */
export function ellipsis(context: CanvasRenderingContext2D, text: string, width: number): string {
  if (context.measureText(text).width <= width) return text;
  if (width <= 0) return "";
  let shown = text;
  while (shown.length > 1 && context.measureText(`${shown}…`).width > width) shown = shown.slice(0, -1);
  return `${shown.trimEnd()}…`;
}

/** Bricht Text in Zeilen um (Schrift muss gesetzt sein), höchstens `lines` Zeilen, die letzte notfalls gekürzt. */
export function wrap(context: CanvasRenderingContext2D, text: string, width: number, lines: number): string[] {
  const words = text.split(/\s+/).filter(Boolean);
  const result: string[] = [];
  let line = "";
  for (const [index, word] of words.entries()) {
    const next = line ? `${line} ${word}` : word;
    if (context.measureText(next).width <= width || !line) {
      line = next;
      continue;
    }
    result.push(line);
    line = word;
    if (result.length === lines - 1) {
      line = words.slice(index).join(" ");
      break;
    }
  }
  if (line) result.push(ellipsis(context, line, width));
  return result.slice(0, lines);
}
