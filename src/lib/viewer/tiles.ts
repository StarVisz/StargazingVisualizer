// Kachelraster wie in crates/astro-fits/src/tile.rs: Stufe n verkleinert um 2^n, Kacheln mit höchstens
// TILE_SIZE Pixeln Kantenlänge, Kachel (0, 0) oben links am Bildschirm.

export const TILE_SIZE = 1024;
export const MAX_LEVEL = 15;
/** Kantenlänge, bis zu der die Übersicht reicht, die beim Öffnen ganz geladen wird. */
export const OVERVIEW_SIDE = 2048;

export interface TileKey {
  level: number;
  x: number;
  y: number;
}

export const tileId = ({ level, x, y }: TileKey) => `${level}/${x}/${y}`;

export function levelSize(width: number, height: number, level: number): [number, number] {
  const factor = 2 ** Math.min(level, MAX_LEVEL);
  return [Math.ceil(width / factor), Math.ceil(height / factor)];
}

export function overviewLevel(width: number, height: number, maxSide = OVERVIEW_SIDE): number {
  const side = Math.max(maxSide, 1);
  let level = 0;
  while (level < MAX_LEVEL && Math.max(...levelSize(width, height, level)) > side) level++;
  return level;
}

export function tileGrid(width: number, height: number, level: number): [number, number] {
  const [w, h] = levelSize(width, height, level);
  return [Math.ceil(w / TILE_SIZE), Math.ceil(h / TILE_SIZE)];
}

/** Bereich einer Kachel in Bildpixeln (Stufe 0), am rechten und unteren Rand auf das Bild begrenzt. */
export function tileBounds(width: number, height: number, key: TileKey) {
  const span = TILE_SIZE * 2 ** key.level;
  const x0 = key.x * span;
  const y0 = key.y * span;
  return { x0, y0, x1: Math.min(x0 + span, width), y1: Math.min(y0 + span, height) };
}

/**
 * Stufe, deren Pixel am Bildschirm höchstens ein Gerätepixel groß sind.
 * `devicePerImage`: Gerätepixel je Bildpixel (Zoom mal devicePixelRatio).
 */
export function levelForZoom(devicePerImage: number, maxLevel: number): number {
  if (!(devicePerImage > 0)) return maxLevel;
  const level = Math.floor(Math.log2(1 / devicePerImage));
  return Math.max(0, Math.min(maxLevel, level));
}

/** Sichtbare Kacheln einer Stufe, die nächsten zur Bildschirmmitte zuerst. */
export function visibleTiles(
  width: number,
  height: number,
  level: number,
  view: { x0: number; y0: number; x1: number; y1: number },
): TileKey[] {
  const span = TILE_SIZE * 2 ** level;
  const [columns, rows] = tileGrid(width, height, level);
  const fromX = Math.max(0, Math.floor(view.x0 / span));
  const toX = Math.min(columns - 1, Math.floor(view.x1 / span));
  const fromY = Math.max(0, Math.floor(view.y0 / span));
  const toY = Math.min(rows - 1, Math.floor(view.y1 / span));
  const middle = [(view.x0 + view.x1) / 2, (view.y0 + view.y1) / 2];
  const keys: [TileKey, number][] = [];
  for (let y = fromY; y <= toY; y++) {
    for (let x = fromX; x <= toX; x++) {
      const distance = Math.hypot((x + 0.5) * span - middle[0]!, (y + 0.5) * span - middle[1]!);
      keys.push([{ level, x, y }, distance]);
    }
  }
  return keys.sort((a, b) => a[1] - b[1]).map(([key]) => key);
}
