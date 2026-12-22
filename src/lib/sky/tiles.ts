// Kacheln des DSS2-Fotohimmels: wählen, laden, im Grafikspeicher halten.

import type { Camera } from "./camera";
import { cellPoint, COARSEST_TILES, decode, tileOrder, tilePath, visibleCells } from "./healpix";

const SOURCE = "http://himmel.localhost/dss";
const PARALLEL = 8;
/** Je Kachel rund 1,4 MB Grafikspeicher */
const KEEP = 220;
const RETRY_MS = 20_000;
const FADE_MS = 180;
/** Unterteilung einer Kachel, damit sie der Kugel folgt */
export const TILE_GRID = 16;

interface Tile {
  texture: WebGLTexture;
  shape: WebGLVertexArrayObject;
  buffer: WebGLBuffer;
  order: number;
  born: number;
  used: number;
}

export interface VisibleTile {
  texture: WebGLTexture;
  shape: WebGLVertexArrayObject;
  opacity: number;
}

type Build = (positions: Float32Array<ArrayBuffer>) => { shape: WebGLVertexArrayObject; buffer: WebGLBuffer };
type Upload = (image: ImageBitmap) => WebGLTexture;

export class TileLayer {
  #gl: WebGL2RenderingContext;
  #build: Build;
  #upload: Upload;
  #changed: () => void;
  #tiles = new Map<string, Tile>();
  #loading = new Map<string, AbortController>();
  #failed = new Map<string, number>();
  #wanted: { order: number; pixel: number }[] = [];
  #closed = false;

  constructor(gl: WebGL2RenderingContext, build: Build, upload: Upload, changed: () => void) {
    this.#gl = gl;
    this.#build = build;
    this.#upload = upload;
    this.#changed = changed;
  }

  /** Lädt, was diese Ansicht braucht: zuerst die grobe Stufe als Unterlage, dann die scharfe. */
  want(camera: Camera, ratio: number): void {
    const order = tileOrder(180 / Math.PI / (camera.scale * ratio));
    const list = visibleCells(camera, COARSEST_TILES).map((pixel) => ({ order: COARSEST_TILES, pixel }));
    if (order > COARSEST_TILES) list.push(...visibleCells(camera, order).map((pixel) => ({ order, pixel })));
    this.#wanted = list;
    const keys = new Set(list.map(({ order, pixel }) => `${order}/${pixel}`));
    for (const [key, request] of this.#loading) if (!keys.has(key)) request.abort();
    this.#pump();
  }

  /** Fehlgeschlagene Kacheln nach einer Pause erneut versuchen */
  retry(now: number): void {
    if (!this.#failed.size) return;
    let again = false;
    for (const [key, at] of this.#failed) {
      if (now - at < RETRY_MS) continue;
      this.#failed.delete(key);
      again = true;
    }
    if (again) this.#pump();
  }

  /** Geladene Kacheln im Bild, grobe zuerst: Feinere liegen darüber, beim Nachladen entsteht kein Loch. */
  visible(camera: Camera, ratio: number, now: number): { tiles: VisibleTile[]; fading: boolean } {
    const tiles: VisibleTile[] = [];
    let fading = false;
    for (const tile of this.#inView(camera, ratio)) {
      tile.used = now;
      const opacity = Math.min(1, (now - tile.born) / FADE_MS);
      if (opacity < 1) fading = true;
      tiles.push({ texture: tile.texture, shape: tile.shape, opacity });
    }
    return { tiles, fading };
  }

  #inView(camera: Camera, ratio: number): Tile[] {
    const finest = tileOrder(180 / Math.PI / (camera.scale * ratio));
    const loaded = new Set([...this.#tiles.values()].map((tile) => tile.order));
    const found: Tile[] = [];
    for (let order = COARSEST_TILES; order <= finest; order++) {
      if (!loaded.has(order)) continue;
      for (const pixel of visibleCells(camera, order)) {
        const tile = this.#tiles.get(`${order}/${pixel}`);
        if (tile) found.push(tile);
      }
    }
    return found;
  }

  /** Behält nur, was gerade im Bild liegt. */
  keepVisible(camera: Camera, ratio: number): void {
    const keep = new Set(this.#inView(camera, ratio));
    for (const [key, tile] of this.#tiles) {
      if (keep.has(tile)) continue;
      this.#release(tile);
      this.#tiles.delete(key);
    }
  }

  #pump(): void {
    for (const { order, pixel } of this.#wanted) {
      if (this.#loading.size >= PARALLEL) return;
      const key = `${order}/${pixel}`;
      if (!this.#tiles.has(key) && !this.#loading.has(key) && !this.#failed.has(key)) void this.#load(key, order, pixel);
    }
  }

  async #load(key: string, order: number, pixel: number): Promise<void> {
    const request = new AbortController();
    this.#loading.set(key, request);
    let image: ImageBitmap | null = null;
    try {
      const response = await fetch(`${SOURCE}/${tilePath(order, pixel)}`, { signal: request.signal });
      if (!response.ok) throw new Error(`Kachel ${key}: ${response.status}`);
      image = await createImageBitmap(await response.blob());
      if (this.#closed) return;
      const positions = new Float32Array((TILE_GRID + 1) ** 2 * 3);
      const cell = decode(order, pixel);
      let at = 0;
      for (let row = 0; row <= TILE_GRID; row++) {
        for (let column = 0; column <= TILE_GRID; column++) {
          positions.set(cellPoint(order, cell, row / TILE_GRID, column / TILE_GRID), at);
          at += 3;
        }
      }
      const texture = this.#upload(image);
      const now = performance.now();
      this.#tiles.set(key, { texture, ...this.#build(positions), order, born: now, used: now });
      this.#trim();
      this.#changed();
    } catch {
      // Ohne Internet ist das der Normalfall: Milchstraße und Sterne bleiben sichtbar, der Stand unten links sagt es.
      if (!request.signal.aborted) this.#failed.set(key, performance.now());
    } finally {
      image?.close();
      if (this.#loading.get(key) === request) this.#loading.delete(key);
      if (!this.#closed) this.#pump();
    }
  }

  #trim(): void {
    if (this.#tiles.size <= KEEP) return;
    const oldest = [...this.#tiles].sort(([, a], [, b]) => a.used - b.used).slice(0, this.#tiles.size - KEEP);
    for (const [key, tile] of oldest) {
      this.#release(tile);
      this.#tiles.delete(key);
    }
  }

  #release({ texture, shape, buffer }: Tile): void {
    this.#gl.deleteTexture(texture);
    this.#gl.deleteVertexArray(shape);
    this.#gl.deleteBuffer(buffer);
  }

  close(): void {
    this.#closed = true;
    for (const request of this.#loading.values()) request.abort();
    for (const tile of this.#tiles.values()) this.#release(tile);
    this.#tiles.clear();
  }
}
