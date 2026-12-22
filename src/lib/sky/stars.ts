// Sternkatalog `sterne.bin` (gebaut von werkzeuge/himmel-bauen.py): alle Sterne bis 11,5 mag, nach Helligkeitsgruppe und
// Himmelszelle geordnet. So lässt sich je Ansicht nur zeichnen, was hell genug ist und im Bild liegt.

import { angleDeg, type Camera } from "./camera";
import { cellCap, decode, type Cap } from "./healpix";

export const STAR_BYTES = 12;

export interface StarCatalog {
  count: number;
  /** Grenzhelligkeit jeder Gruppe, hellste zuerst */
  bands: number[];
  /** Erster Stern je Gruppe und Zelle, am Ende die Gesamtzahl */
  starts: Uint32Array;
  cells: Cap[];
  /** 12 Bytes je Stern: RA und Dec als u32, Helligkeit und Farbe als u16 */
  stars: Uint8Array<ArrayBuffer>;
}

/** Wirft bei einer fremden oder abgeschnittenen Datei. */
export function parseStars(buffer: ArrayBuffer): StarCatalog {
  const view = new DataView(buffer);
  const magic = buffer.byteLength >= 24 ? String.fromCharCode(...new Uint8Array(buffer, 0, 8)) : "";
  if (magic !== "STERNE01") throw new Error("sterne.bin ist kein Sternkatalog dieser Fassung");
  const [count, bandCount, order] = [view.getUint32(8, true), view.getUint32(12, true), view.getUint32(16, true)];
  if (bandCount > 32 || order > 5) throw new Error("sterne.bin ist beschädigt");
  const cellCount = 12 * 4 ** order;
  const [bandsAt, startsAt] = [24, 24 + bandCount * 4];
  const starsAt = startsAt + (bandCount * cellCount + 1) * 4;
  if (buffer.byteLength !== starsAt + count * STAR_BYTES) throw new Error("sterne.bin ist unvollständig");
  return {
    count,
    bands: [...new Float32Array(buffer, bandsAt, bandCount)],
    starts: new Uint32Array(buffer, startsAt, bandCount * cellCount + 1),
    cells: Array.from({ length: cellCount }, (_, pixel) => cellCap(order, decode(order, pixel))),
    stars: new Uint8Array(buffer, starsAt),
  };
}

/** Schwächste gezeigte Sterne: weit draußen wenige helle, beim Hineinzoomen stufenlos mehr. */
export function magnitudeLimit(fov: number): number {
  const t = Math.min(1, Math.max(0, Math.log2(180 / fov) / Math.log2(180 / 6)));
  return 6.3 + t * 5.2;
}

/** Zusammenhängende Bereiche `[erster, Anzahl]`, die für diese Ansicht zu zeichnen sind */
export function starRanges(catalog: StarCatalog, camera: Camera, limit: number): [first: number, count: number][] {
  const { starts, cells, bands } = catalog;
  const visible = cells.map((cell) => angleDeg(cell.center, camera.forward) <= camera.reach + cell.radius);
  const ranges: [number, number][] = [];
  for (let band = 0; band < bands.length; band++) {
    if (band > 0 && (bands[band - 1] ?? 0) >= limit) break;
    for (let cell = 0; cell < cells.length; cell++) {
      if (!visible[cell]) continue;
      const index = band * cells.length + cell;
      const [from, to] = [starts[index] ?? 0, starts[index + 1] ?? 0];
      if (from === to) continue;
      const last = ranges.at(-1);
      if (last && last[0] + last[1] === from) last[1] += to - from;
      else ranges.push([from, to - from]);
    }
  }
  return ranges;
}
