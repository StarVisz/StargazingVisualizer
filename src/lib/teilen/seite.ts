// Flächen auf einer Exportseite: wo Schrift stehen darf, was frei bleibt, und der Hinweis zur Schärfe in Worten.

import type { Rect } from "../himmelsraster";
import { type Box, frameAround } from "../tafeln/annotationen";
import type { Page, Sharpness } from "./vorgaben";

/** Abstand der Schrift zur Schnittkante im Druck. Druckereien verlangen meist 3 mm. */
const SAFE_MM = 4;
export const safeMargin = (page: Page): number => (page.dpi ? Math.round((SAFE_MM / 25.4) * page.dpi) : 0);

/** Fläche, in der Schrift stehen darf: Endformat ohne verdeckte Streifen, im Druck mit Abstand zur Schnittkante. */
export function safeArea(page: Page): Rect {
  const margin = safeMargin(page);
  let top = page.trim.y + margin;
  let bottom = page.trim.y + page.trim.height - margin;
  for (const strip of page.covered) {
    if (strip.y <= page.trim.y) top = Math.max(top, strip.y + strip.height);
    else bottom = Math.min(bottom, strip.y);
  }
  return { x: page.trim.x + margin, y: top, width: page.trim.width - 2 * margin, height: bottom - top };
}

/** Alles außerhalb von `inner` als Streifen. Dorthin kommen keine Namen. */
export function outside(page: Page, inner: Rect): Box[] {
  return frameAround([0, 0, page.width, page.height], [inner.x, inner.y, inner.x + inner.width, inner.y + inner.height]);
}

const zahl = (value: number, digits: number) => value.toLocaleString("de-DE", { maximumFractionDigits: digits });

/** Hinweis zur Schärfe. `null` am Bildschirm, wenn nichts zu sagen ist. */
export function sharpnessText({ level, dpi, enlarged, largestCm }: Sharpness): string | null {
  if (dpi === null) {
    if (level === "gut") return null;
    const how = level === "weich" ? "wirkt etwas weich" : "wirkt unscharf";
    return `Der Ausschnitt wird ${zahl(enlarged, 1)}-fach vergrößert und ${how}.`;
  }
  if (level === "gut") return `${zahl(dpi, 0)} dpi, scharf genug für diese Größe.`;
  const how = level === "weich" ? "Der Druck wird etwas weich" : "Der Druck wird deutlich unscharf";
  const limit = largestCm ? ` Scharf bleibt dieser Ausschnitt bis etwa ${zahl(largestCm[0], 1)} × ${zahl(largestCm[1], 1)} cm.` : "";
  return `Nur ${zahl(dpi, 0)} dpi. ${how}.${limit}`;
}

/** Maße der Datei in Worten: `2550 × 3578 px, 21 × 29,7 cm mit 3 mm Beschnitt`. */
export function pageText(page: Page): string {
  const pixels = `${page.width} × ${page.height} px`;
  if (!page.dpi) return pixels;
  const cm = (value: number) => zahl(Math.round((value / page.dpi!) * 25.4) / 10, 1);
  return `${pixels}, ${cm(page.trim.width)} × ${cm(page.trim.height)} cm mit 3 mm Beschnitt`;
}
