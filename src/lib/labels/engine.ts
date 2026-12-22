// Zoomabhängige Beschriftung: welche Namen bei welchem Bildfeld erscheinen und wo sie stehen.
//
// Reine Rechnung ohne Zeichnen, damit Viewer und Observatorium sie teilen können. Grundlage ist eine
// Punkteformel: feste Wichtigkeit aus der Feldabfrage, dazu ein
// Anteil, der von der Größe am Bildschirm abhängt, und ein Haltebonus gegen Flackern.

/** Gruppen, die sich einzeln ausblenden lassen. */
export type Category = "nebel" | "galaxien" | "haufen" | "dunkelwolken" | "sterne" | "sonstige";

export const CATEGORIES: [Category, string][] = [
  ["nebel", "Nebel"],
  ["galaxien", "Galaxien"],
  ["haufen", "Sternhaufen"],
  ["dunkelwolken", "Dunkelwolken"],
  ["sterne", "Sterne"],
  ["sonstige", "Sonstige"],
];

export function categoryOf(kind: string): Category {
  switch (kind) {
    case "galaxy":
      return "galaxien";
    case "nebula":
    case "hii-region":
    case "planetary-nebula":
    case "supernova-remnant":
    case "cluster-nebula":
      return "nebel";
    case "dark-nebula":
      return "dunkelwolken";
    case "open-cluster":
    case "globular-cluster":
    case "association":
      return "haufen";
    case "star":
    case "double-star":
      return "sterne";
    default:
      return "sonstige";
  }
}

export interface LabelItem {
  id: string;
  category: Category;
  /** Erste Zeile, z. B. „Pelikannebel“ */
  name: string;
  /** Zweite Zeile, z. B. „IC 5070“ oder „4,8 mag“ */
  detail: string;
  /** Feste Wichtigkeit aus der Feldabfrage */
  base: number;
  /** Lage im Bild (Bildpunkte, 0/0 oben links) */
  x: number;
  y: number;
  /** Große Achse in Bildpixeln, `null` wenn unbekannt */
  size: number | null;
  /** Umrisse oder Ellipse als Linienzüge in Bildpunkten */
  shapes: [number, number][][];
  /** `true` bei echten Umrissen aus dem Katalog, `false` bei einer Ellipse aus den Achsen */
  contour: boolean;
  /** Stern: kleiner Kreis als Markierung */
  star: boolean;
}

/** Sichtbarer Ausschnitt in CSS-Pixeln. */
export interface Frame {
  /** Bildschirmpunkte je Bildpixel */
  zoom: number;
  /** Bildpunkt an der oberen linken Ecke */
  x: number;
  y: number;
  width: number;
  height: number;
  imageWidth: number;
  imageHeight: number;
  /** Grad je Bildpixel */
  degPerPixel: number;
}

export interface TextSize {
  width: number;
  height: number;
}

export interface Placement {
  item: LabelItem;
  score: number;
  /** Markierung am Bildschirm */
  sx: number;
  sy: number;
  /** Radius der Markierung, an dem die Führungslinie beginnt */
  radius: number;
  /** Kasten der Schrift: links, oben, rechts, unten */
  box: [number, number, number, number];
  /** Index in ANCHORS */
  anchor: number;
  /** Großer Name in Serifenschrift */
  prominent: boolean;
}

/** Ein gezeichneter Name. */
export interface DrawnLabel {
  placement: Placement;
  /** Kasten der Schrift relativ zur Markierung */
  offset: [number, number, number, number];
  alpha: number;
}

/** Richtungen für den Text, wie in Kartenwerken: rechts oben zuerst. */
export const ANCHORS: [number, number][] = [
  [1, -1],
  [1, 1],
  [-1, -1],
  [-1, 1],
  [1, 0],
  [-1, 0],
  [0, -1],
  [0, 1],
];

/** Haltebonus für Namen, die schon zu sehen waren: verhindert Flackern an der Schwelle. */
const STICKY = 6;
/** Ab dieser Wertung wird der Name groß in Serifenschrift gesetzt. */
const PROMINENT = 105;
const MARGIN = 4;
const DARK_PENALTY = -10;
/** Höchstens so viele Dunkelwolken gleichzeitig, auch wenn sonst nichts zu beschriften ist. */
const DARK_LIMIT = 3;
/** Bildschirmfläche (CSS-Pixel²) je Name: im ganzen Seestar-Bild rund neun Namen, nah dran mehr. */
const AREA_PER_LABEL = 45_000;

/** Bildschirmposition eines Bildpunkts. */
export function toScreen(frame: Frame, x: number, y: number): [number, number] {
  return [(x - frame.x) * frame.zoom, (y - frame.y) * frame.zoom];
}

/** Sichtbarer Teil des Bildes in Bildpixeln. */
function visibleImage(frame: Frame): [number, number, number, number] {
  return [
    Math.max(0, frame.x),
    Math.max(0, frame.y),
    Math.min(frame.imageWidth, frame.x + frame.width / frame.zoom),
    Math.min(frame.imageHeight, frame.y + frame.height / frame.zoom),
  ];
}

/** Kantenlänge des sichtbaren Bildausschnitts in Grad (Wurzel der Fläche), leerer Rand zählt nicht mit. */
export function visibleFieldDeg(frame: Frame): number {
  const [x0, y0, x1, y1] = visibleImage(frame);
  const area = Math.max(0, x1 - x0) * Math.max(0, y1 - y0);
  return Math.sqrt(area) * frame.degPerPixel;
}

/** Höchstzahl der Namen nach der sichtbaren Bildfläche am Bildschirm. */
export function labelBudget(frame: Frame): number {
  const [x0, y0, x1, y1] = visibleImage(frame);
  const area = Math.max(0, x1 - x0) * Math.max(0, y1 - y0) * frame.zoom * frame.zoom;
  return Math.max(6, Math.min(40, Math.round(area / AREA_PER_LABEL)));
}

/**
 * Mindestwertung für ein Bildfeld. Stützstellen nach der Tabelle in 02-catalogs.md, dazwischen
 * logarithmisch verbunden, damit beim Zoomen keine Sprünge entstehen.
 */
export function minimumScore(fieldDeg: number): number {
  const points: [number, number][] = [
    [0.63, 30],
    [1.26, 46],
    [3.16, 62],
    [10, 78],
    [35, 95],
  ];
  const f = Math.log(Math.max(fieldDeg, 1e-6));
  const [first, last] = [points[0]!, points[points.length - 1]!];
  if (f <= Math.log(first[0])) return first[1];
  if (f >= Math.log(last[0])) return last[1];
  for (let i = 1; i < points.length; i++) {
    const [d1, s1] = points[i - 1]!;
    const [d2, s2] = points[i]!;
    if (f <= Math.log(d2)) return s1 + ((f - Math.log(d1)) / (Math.log(d2) - Math.log(d1))) * (s2 - s1);
  }
  return last[1];
}

/** Wertung bei diesem Zoom: zu kleine und bildfüllende Objekte verlieren, gut sichtbare gewinnen. */
export function viewScore(item: LabelItem, frame: Frame, wasVisible: boolean): number {
  let fit = 0;
  if (item.size !== null) {
    const pixels = item.size * frame.zoom;
    const viewport = Math.min(frame.width, frame.height);
    if (pixels < 2) fit = -15;
    else if (pixels < 3) fit = -6;
    else if (pixels < 12) fit = 0;
    else if (pixels <= 0.65 * viewport) fit = 12;
    else if (pixels <= 0.9 * viewport) fit = 4;
    else fit = -25;
  }
  // Dunkelwolken füllen sonst beim Hineinzoomen die Ansicht (Probe am Herznebel: 12 von 20 Namen).
  const dark = item.category === "dunkelwolken" ? DARK_PENALTY : 0;
  return item.base + fit + dark + (wasVisible ? STICKY : 0);
}

function overlaps(a: [number, number, number, number], b: [number, number, number, number]): boolean {
  return a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1];
}

/** Radius der Markierung: Sterne kleiner Kreis, Objekte nach ihrer Größe am Bildschirm. */
export function markerRadius(item: LabelItem, frame: Frame): number {
  if (item.star) return 8;
  if (item.size === null) return 9;
  return Math.max(8, Math.min((item.size * frame.zoom) / 2, 60));
}

/**
 * Wählt und platziert die Namen. `previous` enthält für jeden zuletzt sichtbaren Namen seine Richtung, die zuerst
 * wieder versucht wird. `measure` liefert die Größe des Textblocks.
 */
export function placeLabels(
  items: LabelItem[],
  frame: Frame,
  previous: Map<string, number>,
  hidden: ReadonlySet<Category>,
  measure: (item: LabelItem, prominent: boolean) => TextSize,
  /** Flächen in Bildschirmpunkten, die frei bleiben müssen (Text einer Infotafel, Kompass) */
  blocked: [number, number, number, number][] = [],
): { placements: Placement[]; minimum: number; outlined: Set<string> } {
  const minimum = minimumScore(visibleFieldDeg(frame));
  const candidates: { item: LabelItem; score: number }[] = [];
  const outlined = new Set<string>();
  for (const item of items) {
    if (hidden.has(item.category)) continue;
    const score = viewScore(item, frame, previous.has(item.id));
    if (score < minimum) continue;
    outlined.add(item.id);
    candidates.push({ item, score });
  }
  candidates.sort((a, b) => b.score - a.score || a.item.id.localeCompare(b.item.id));

  const taken: [number, number, number, number][] = [...blocked];
  const placements: Placement[] = [];
  const budget = labelBudget(frame);
  let dark = 0;
  for (const { item, score } of candidates) {
    if (placements.length >= budget) break;
    if (item.category === "dunkelwolken" && dark >= DARK_LIMIT) continue;
    // Liegt die Mitte außerhalb des Bildes oder der Ansicht, bleibt nur der Umriss.
    if (item.x < 0 || item.y < 0 || item.x > frame.imageWidth || item.y > frame.imageHeight) continue;
    const [sx, sy] = toScreen(frame, item.x, item.y);
    if (sx < 0 || sy < 0 || sx > frame.width || sy > frame.height) continue;
    if (blocked.some(([left, top, right, bottom]) => sx > left && sx < right && sy > top && sy < bottom)) continue;
    const radius = markerRadius(item, frame);
    const prominent = score > PROMINENT;
    const text = measure(item, prominent);
    const order = previous.has(item.id)
      ? [previous.get(item.id)!, ...ANCHORS.keys()].filter((a, i, all) => all.indexOf(a) === i)
      : [...ANCHORS.keys()];
    for (const anchor of order) {
      const box = boxFor(sx, sy, radius, text, anchor);
      const padded: [number, number, number, number] = [box[0] - 5, box[1] - 3, box[2] + 5, box[3] + 3];
      const inside =
        padded[0] > MARGIN &&
        padded[1] > MARGIN &&
        padded[2] < frame.width - MARGIN &&
        padded[3] < frame.height - MARGIN;
      if (!inside || taken.some((other) => overlaps(padded, other))) continue;
      taken.push(padded, [sx - 6, sy - 6, sx + 6, sy + 6]);
      placements.push({ item, score, sx, sy, radius, box, anchor, prominent });
      if (item.category === "dunkelwolken") dark += 1;
      break;
    }
  }
  return { placements, minimum, outlined };
}

/** Textkasten neben der Markierung in Richtung `anchor`. */
export function boxFor(
  sx: number,
  sy: number,
  radius: number,
  text: TextSize,
  anchor: number,
): [number, number, number, number] {
  const [dx, dy] = ANCHORS[anchor] ?? [1, -1];
  const ax = sx + dx * (radius * 0.7 + 14);
  const ay = sy + dy * (radius * 0.7 + 10);
  const left = dx > 0 ? ax : dx < 0 ? ax - text.width : ax - text.width / 2;
  const top = dy > 0 ? ay : dy < 0 ? ay - text.height : ay - text.height / 2;
  return [left, top, left + text.width, top + text.height];
}

/**
 * Name oder Markierung unter einem Punkt am Bildschirm. Die Schrift gewinnt, sonst zählt die nächste Markierung.
 * `maxReach` begrenzt, wie weit neben der Mitte eines großen Objekts ein Klick noch gilt.
 */
export function labelAt(entries: Iterable<DrawnLabel>, frame: Frame, x: number, y: number, maxReach = 40): LabelItem | null {
  let best: LabelItem | null = null;
  let bestDistance = Infinity;
  for (const { placement, offset, alpha } of entries) {
    if (alpha < 0.5) continue;
    const { item, radius } = placement;
    const [sx, sy] = toScreen(frame, item.x, item.y);
    const inBox = x >= sx + offset[0] - 4 && x <= sx + offset[2] + 4 && y >= sy + offset[1] - 4 && y <= sy + offset[3] + 4;
    if (inBox) return item;
    const distance = Math.hypot(x - sx, y - sy);
    const reach = item.star ? 12 : Math.max(12, Math.min(radius, maxReach));
    if (distance <= reach && distance < bestDistance) {
      best = item;
      bestDistance = distance;
    }
  }
  return best;
}
