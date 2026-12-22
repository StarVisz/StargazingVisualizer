// Kachelkarte des Speichers: Flächen im Verhältnis der Größe, möglichst quadratisch (Bruls, Huizing, van Wijk 2000).

export interface Tile<T> {
  item: T;
  x: number;
  y: number;
  width: number;
  height: number;
}

interface Entry<T> {
  item: T;
  value: number;
  index: number;
}

interface Piece {
  length: number;
  spaceBefore: boolean;
}

/** Größtes Seitenverhältnis in einem Streifen, dimensionslos ohne Überlauf bei großen Byte-Werten. */
function worstRatio(aspect: number, remainingValue: number, stripValue: number, maxVal: number, minVal: number): number {
  const wide = aspect * (remainingValue / stripValue) * (maxVal / stripValue);
  const narrow = ((stripValue / remainingValue) * (stripValue / minVal)) / aspect;
  return wide > narrow ? wide : narrow;
}

/**
 * Verteilt die Fläche `width` × `height` auf alle Einträge mit Wert über 0, größte zuerst. Die Kacheln überlappen nicht
 * und füllen die Fläche ganz. Gleiche Eingabe ergibt gleiche Ausgabe.
 */
export function squarify<T>(items: readonly T[], value: (item: T) => number, width: number, height: number): Tile<T>[] {
  if (!Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0 || items.length === 0) {
    return [];
  }

  const entries: Entry<T>[] = [];
  for (let i = 0; i < items.length; i++) {
    const item = items[i]!;
    const v = value(item);
    if (Number.isFinite(v) && v > 0) {
      entries.push({ item, value: v, index: i });
    }
  }
  const count = entries.length;
  if (count === 0) return [];

  entries.sort((a, b) => b.value - a.value || a.index - b.index);

  // Suffixsummen von klein nach groß vermeiden O(n²) und minimieren Rundungsfehler.
  const suffix = new Float64Array(count + 1);
  for (let i = count - 1; i >= 0; i--) {
    suffix[i] = suffix[i + 1]! + entries[i]!.value;
  }
  if (!Number.isFinite(suffix[0]!) || suffix[0]! <= 0) return [];

  const tiles: Tile<T>[] = [];
  let x0 = 0;
  let y0 = 0;
  const x1 = width;
  const y1 = height;
  let start = 0;

  while (start < count) {
    const rw = x1 - x0;
    const rh = y1 - y0;
    if (rw <= 0 || rh <= 0) {
      for (let i = start; i < count; i++) {
        tiles.push({ item: entries[i]!.item, x: x0, y: y0, width: 0, height: 0 });
      }
      break;
    }

    const remainingValue = suffix[start]!;
    const vertical = rw >= rh;
    const aspect = vertical ? rh / rw : rw / rh;

    const first = entries[start]!;
    const maxVal = first.value;
    let stripValue = maxVal;
    let bestWorst = worstRatio(aspect, remainingValue, stripValue, maxVal, maxVal);
    let end = start + 1;

    while (end < count) {
      const nextVal = entries[end]!.value;
      const nextSum = stripValue + nextVal;
      const nextWorst = worstRatio(aspect, remainingValue, nextSum, maxVal, nextVal);
      if (nextWorst <= bestWorst) {
        stripValue = nextSum;
        bestWorst = nextWorst;
        end += 1;
      } else {
        break;
      }
    }

    const isLastStrip = end === count;
    if (vertical) {
      const stripW = isLastStrip ? rw : Math.min(rw, Math.max(0, rw * (stripValue / remainingValue)));
      let curY = y0;
      let acc = 0;
      for (let i = start; i < end; i++) {
        const entry = entries[i]!;
        acc += entry.value;
        const tileH =
          i === end - 1
            ? Math.max(0, y1 - curY)
            : Math.max(0, Math.min(y1 - curY, y0 + rh * (acc / stripValue) - curY));
        tiles.push({ item: entry.item, x: x0, y: curY, width: stripW, height: tileH });
        curY = Math.min(y1, curY + tileH);
      }
      x0 = isLastStrip ? x1 : Math.min(x1, x0 + stripW);
    } else {
      const stripH = isLastStrip ? rh : Math.min(rh, Math.max(0, rh * (stripValue / remainingValue)));
      let curX = x0;
      let acc = 0;
      for (let i = start; i < end; i++) {
        const entry = entries[i]!;
        acc += entry.value;
        const tileW =
          i === end - 1
            ? Math.max(0, x1 - curX)
            : Math.max(0, Math.min(x1 - curX, x0 + rw * (acc / stripValue) - curX));
        tiles.push({ item: entry.item, x: curX, y: y0, width: tileW, height: stripH });
        curX = Math.min(x1, curX + tileW);
      }
      y0 = isLastStrip ? y1 : Math.min(y1, y0 + stripH);
    }

    start = end;
  }

  return tiles;
}

function splitPieces(name: string): Piece[] {
  const trimmed = name.trim();
  if (!trimmed) return [];
  const words = trimmed.split(/\s+/);
  const pieces: Piece[] = [];
  for (let w = 0; w < words.length; w++) {
    const word = words[w]!;
    const parts = word.match(/[^-]+-+|[^-]+|-+/g);
    if (!parts) continue;
    for (let p = 0; p < parts.length; p++) {
      pieces.push({
        length: parts[p]!.length,
        spaceBefore: w > 0 && p === 0,
      });
    }
  }
  return pieces;
}

/**
 * Schriftgröße des Namens auf einer Kachel in Pixeln, `null`, wenn er mit der Größenangabe darunter nicht hineinpasst.
 */
export function labelSize(name: string, width: number, height: number): number | null {
  if (!Number.isFinite(width) || !Number.isFinite(height) || width < 46 || height < 46) {
    return null;
  }
  const pieces = splitPieces(name);
  if (pieces.length === 0) return null;

  const maxWidth200 = (width - 20) * 200;
  // 9 px oben, 9 px unten und 17 px für die Größenangabe darunter.
  const maxHeight200 = (height - 35) * 200;
  const maxHalfPx = (width < 170 || height < 110 ? 14 : 20) * 2;
  const minHalfPx = 19; // 9,5 px

  let longest = 0;
  for (const piece of pieces) {
    if (piece.length > longest) longest = piece.length;
  }

  for (let half = maxHalfPx; half >= minHalfPx; half--) {
    // 0,54 · (half / 2) = (54 · half) / 200 ohne Binärrundungsfehler bei 0,54 und 1,16.
    const charWidth200 = 54 * half;
    if (longest * charWidth200 > maxWidth200) continue;

    let lines = 1;
    let lineChars = pieces[0]!.length;
    for (let i = 1; i < pieces.length; i++) {
      const piece = pieces[i]!;
      const nextChars = lineChars + (piece.spaceBefore ? 1 : 0) + piece.length;
      if (nextChars * charWidth200 <= maxWidth200) {
        lineChars = nextChars;
      } else {
        lines += 1;
        lineChars = piece.length;
      }
    }

    if (lines * 116 * half <= maxHeight200) {
      return half / 2;
    }
  }

  return null;
}
