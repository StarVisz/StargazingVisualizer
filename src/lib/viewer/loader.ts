// Lädt FITS-Kacheln über pixel:// und übergibt sie dem Renderer. Höchstens PARALLEL Anfragen gleichzeitig,
// nicht mehr gebrauchte werden abgebrochen. Die Übersicht bleibt immer geladen, feinere Kacheln werden nach
// längster Nichtbenutzung verworfen, sobald die Speichergrenze erreicht ist.

import type { Renderer } from "./renderer";
import { type TileKey, tileBounds, tileId } from "./tiles";

const PARALLEL = 4;
/** Grafikspeicher für Kacheln, die Übersicht nicht mitgezählt. */
const GPU_BUDGET = 900 * 1024 * 1024;
/** So viele Kacheln behalten ihre Werte zusätzlich im Arbeitsspeicher, für die Anzeige unter dem Mauszeiger. */
const CPU_TILES = 8;
/** Wartezeiten vor dem zweiten und dritten Versuch je Kachel (ms). Danach wird sie aufgegeben. */
const RETRY_DELAYS = [500, 2000] as const;
const MAX_ATTEMPTS = RETRY_DELAYS.length + 1;

export type TileRenderer = Pick<Renderer, "has" | "addFloat" | "remove" | "bytes">;

export interface CpuTile {
  key: TileKey;
  data: Float32Array;
  width: number;
  height: number;
  channels: number;
}

export class TileLoader {
  private desired: TileKey[] = [];
  private desiredIds = new Set<string>();
  private readonly running = new Map<string, AbortController>();
  private readonly lastUse = new Map<string, number>();
  private readonly cpu = new Map<string, CpuTile>();
  private readonly pinned = new Set<string>();
  private readonly failures = new Map<string, number>();
  private readonly errors = new Map<string, string>();
  private readonly timers = new Map<string, ReturnType<typeof setTimeout>>();
  private disposed = false;
  /** Die Datei hat sich seit dem Einlesen geändert (HTTP 409): Der Lader fordert nichts mehr an. */
  stale = false;
  /** Letzter Ladefehler einer noch offenen Kachel, für die Anzeige. */
  error: string | null = null;

  constructor(
    private readonly renderer: TileRenderer,
    private readonly url: (key: TileKey) => string,
    private readonly size: { width: number; height: number },
    private readonly changed: () => void,
  ) {}

  /** Kacheln, die nie verworfen werden (Übersicht). */
  pin(keys: TileKey[]) {
    for (const key of keys) this.pinned.add(tileId(key));
  }

  /** Neue Wunschliste, wichtigste zuerst. Laufende Anfragen, die nicht mehr darin stehen, werden abgebrochen. */
  request(keys: TileKey[]) {
    if (this.disposed || this.stale) return;
    const now = performance.now();
    const desired: TileKey[] = [];
    const ids = new Set<string>();
    for (const key of keys) {
      const id = tileId(key);
      this.lastUse.set(id, now);
      if (ids.has(id)) continue;
      ids.add(id);
      desired.push(key);
    }
    this.desired = desired;
    this.desiredIds = ids;
    for (const [id, controller] of this.running) {
      if (!ids.has(id) && !this.pinned.has(id)) {
        controller.abort();
        this.running.delete(id);
      }
    }
    this.refreshError();
    this.pump();
  }

  get busy(): boolean {
    if (this.disposed || this.stale) return false;
    if (this.running.size > 0) return true;
    return this.desired.some((key) => {
      const id = tileId(key);
      return !this.renderer.has(id) && !this.isAbandoned(id);
    });
  }

  /** Feinste Kachel mit Werten im Arbeitsspeicher, die den Bildpunkt enthält. */
  sample(x: number, y: number): number[] | null {
    let best: CpuTile | null = null;
    for (const tile of this.cpu.values()) {
      const { x0, y0, x1, y1 } = tileBounds(this.size.width, this.size.height, tile.key);
      if (x < x0 || y < y0 || x >= x1 || y >= y1) continue;
      if (!best || tile.key.level < best.key.level) best = tile;
    }
    if (!best) return null;
    const { x0, y0 } = tileBounds(this.size.width, this.size.height, best.key);
    const factor = 2 ** best.key.level;
    const column = Math.min(best.width - 1, Math.floor((x - x0) / factor));
    const row = Math.min(best.height - 1, Math.floor((y - y0) / factor));
    const plane = best.width * best.height;
    const values: number[] = [];
    for (let channel = 0; channel < best.channels; channel++) {
      values.push(best.data[channel * plane + row * best.width + column] ?? Number.NaN);
    }
    return values;
  }

  dispose() {
    this.disposed = true;
    this.desired = [];
    this.desiredIds.clear();
    for (const timer of this.timers.values()) clearTimeout(timer);
    this.timers.clear();
    for (const controller of this.running.values()) controller.abort();
    this.running.clear();
    this.cpu.clear();
  }

  private isAbandoned(id: string): boolean {
    return (this.failures.get(id) ?? 0) >= MAX_ATTEMPTS;
  }

  private finishRunning(id: string, controller: AbortController) {
    if (this.running.get(id) === controller) this.running.delete(id);
  }

  private clearFailure(id: string) {
    this.failures.delete(id);
    this.errors.delete(id);
    const timer = this.timers.get(id);
    if (timer !== undefined) {
      clearTimeout(timer);
      this.timers.delete(id);
    }
  }

  private refreshError() {
    let latest: string | null = null;
    for (const [id, message] of this.errors) {
      if (this.desiredIds.has(id) || this.running.has(id)) latest = message;
    }
    this.error = latest;
  }

  private recordFailure(id: string, message: string) {
    const attempts = (this.failures.get(id) ?? 0) + 1;
    this.failures.set(id, attempts);
    this.errors.delete(id);
    this.errors.set(id, message);
    this.refreshError();
    const delay = RETRY_DELAYS[attempts - 1];
    if (delay !== undefined) {
      const existing = this.timers.get(id);
      if (existing !== undefined) clearTimeout(existing);
      const timer = setTimeout(() => {
        this.timers.delete(id);
        if (!this.disposed && !this.stale) this.pump();
      }, delay);
      this.timers.set(id, timer);
    }
  }

  private markStale() {
    if (this.stale || this.disposed) return;
    this.stale = true;
    this.desired = [];
    this.desiredIds.clear();
    for (const timer of this.timers.values()) clearTimeout(timer);
    this.timers.clear();
    for (const controller of this.running.values()) controller.abort();
    this.running.clear();
    this.errors.clear();
    this.error = null;
    this.changed();
  }

  private pump() {
    if (this.disposed || this.stale) return;
    for (const key of this.desired) {
      if (this.running.size >= PARALLEL) break;
      const id = tileId(key);
      if (this.renderer.has(id) || this.running.has(id) || this.timers.has(id) || this.isAbandoned(id)) {
        continue;
      }
      const controller = new AbortController();
      this.running.set(id, controller);
      void this.load(key, controller);
    }
  }

  private async load(key: TileKey, controller: AbortController) {
    const id = tileId(key);
    try {
      const response = await fetch(this.url(key), { signal: controller.signal });
      if (this.disposed || this.stale || controller.signal.aborted) return;
      if (response.status === 409) {
        this.markStale();
        return;
      }
      if (!response.ok) {
        const text = await response.text();
        throw new Error(text || `HTTP ${response.status}`);
      }
      const width = Number(response.headers.get("x-tile-width"));
      const height = Number(response.headers.get("x-tile-height"));
      const channels = Number(response.headers.get("x-tile-channels"));
      const data = new Float32Array(await response.arrayBuffer());
      if (this.disposed || this.stale || controller.signal.aborted) return;
      if (!(width > 0 && height > 0 && channels > 0) || data.length !== width * height * channels) {
        throw new Error(`Kachel ${id} hat unerwartete Maße`);
      }
      this.finishRunning(id, controller);
      this.renderer.addFloat(id, data, width, height, channels, tileBounds(this.size.width, this.size.height, key));
      this.remember({ key, data, width, height, channels });
      this.evict();
      this.clearFailure(id);
      this.refreshError();
      this.pump();
      this.changed();
    } catch (error) {
      this.finishRunning(id, controller);
      if (controller.signal.aborted || this.disposed || this.stale) {
        this.pump();
        return;
      }
      this.recordFailure(id, error instanceof Error ? error.message : String(error));
      this.pump();
      this.changed();
    } finally {
      this.finishRunning(id, controller);
    }
  }

  private remember(tile: CpuTile) {
    const id = tileId(tile.key);
    this.cpu.delete(id);
    this.cpu.set(id, tile);
    const removable = [...this.cpu.keys()].filter((other) => !this.pinned.has(other));
    while (removable.length > CPU_TILES) this.cpu.delete(removable.shift()!);
  }

  private evict() {
    if (this.renderer.bytes <= GPU_BUDGET) return;
    const candidates = [...this.lastUse.entries()]
      .filter(([id]) => !this.pinned.has(id) && this.renderer.has(id))
      .sort((a, b) => a[1] - b[1]);
    for (const [id] of candidates) {
      if (this.renderer.bytes <= GPU_BUDGET) break;
      this.renderer.remove(id);
      this.cpu.delete(id);
      this.lastUse.delete(id);
    }
  }
}
