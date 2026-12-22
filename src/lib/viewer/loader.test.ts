import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TileLoader, type TileRenderer } from "./loader";
import type { TileKey } from "./tiles";

interface FakeResponse {
  ok: boolean;
  status: number;
  headers: { get: (name: string) => string | null };
  text: () => Promise<string>;
  arrayBuffer: () => Promise<ArrayBuffer>;
}

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (reason?: unknown) => void;
}

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function tileResponse(width = 4, height = 4, channels = 1): FakeResponse {
  const data = new Float32Array(width * height * channels);
  const headers = new Map([
    ["x-tile-width", String(width)],
    ["x-tile-height", String(height)],
    ["x-tile-channels", String(channels)],
  ]);
  return {
    ok: true,
    status: 200,
    headers: { get: (name) => headers.get(name.toLowerCase()) ?? null },
    text: async () => "",
    arrayBuffer: async () => data.buffer,
  };
}

function errorResponse(status: number, message = "Lesefehler"): FakeResponse {
  return {
    ok: false,
    status,
    headers: { get: () => null },
    text: async () => message,
    arrayBuffer: async () => new ArrayBuffer(0),
  };
}

class FakeRenderer implements TileRenderer {
  private readonly tiles = new Map<string, number>();

  get bytes(): number {
    let total = 0;
    for (const size of this.tiles.values()) total += size;
    return total;
  }

  has(id: string): boolean {
    return this.tiles.has(id);
  }

  addFloat(id: string, planes: Float32Array) {
    this.tiles.set(id, planes.byteLength);
  }

  remove(id: string) {
    this.tiles.delete(id);
  }
}

async function flush() {
  for (let i = 0; i < 6; i++) await Promise.resolve();
}

const tileA: TileKey = { level: 0, x: 0, y: 0 };
const tileB: TileKey = { level: 0, x: 1, y: 0 };
const tileC: TileKey = { level: 0, x: 2, y: 0 };
const tileUrl = (key: TileKey) => `http://pixel.localhost/1/100/${key.level}/${key.x}/${key.y}`;

describe("TileLoader", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  it("begrenzt dauerhafte Fehler auf drei Versuche mit 0,5 s und 2 s Pause, auch bei erneutem request()", async () => {
    let attempts = 0;
    const fetchMock = vi.fn(async () => {
      attempts += 1;
      return errorResponse(500, `Fehler ${attempts}`);
    });
    vi.stubGlobal("fetch", fetchMock);

    const renderer = new FakeRenderer();
    const snapshots: { busy: boolean; error: string | null }[] = [];
    const loader = new TileLoader(renderer, tileUrl, { width: 2048, height: 2048 }, () => {
      snapshots.push({ busy: loader.busy, error: loader.error });
      // Wie Viewer.svelte: jedes Zeichnen nach changed() fragt die Kachel erneut an.
      loader.request([tileA]);
    });

    loader.request([tileA]);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(loader.busy).toBe(true);
    expect(loader.error).toBeNull();

    await flush();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(loader.busy).toBe(true);
    expect(loader.error).toBe("Fehler 1");

    await vi.advanceTimersByTimeAsync(499);
    await flush();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(loader.busy).toBe(true);

    await vi.advanceTimersByTimeAsync(1);
    await flush();
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(loader.busy).toBe(true);
    expect(loader.error).toBe("Fehler 2");

    await vi.advanceTimersByTimeAsync(1999);
    await flush();
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(loader.busy).toBe(true);

    await vi.advanceTimersByTimeAsync(1);
    await flush();
    expect(fetchMock).toHaveBeenCalledTimes(3);
    expect(loader.busy).toBe(false);
    expect(loader.error).toBe("Fehler 3");

    await vi.advanceTimersByTimeAsync(10_000);
    loader.request([tileA]);
    await flush();
    expect(fetchMock).toHaveBeenCalledTimes(3);
    expect(loader.busy).toBe(false);
    expect(loader.error).toBe("Fehler 3");

    expect(snapshots).toEqual([
      { busy: true, error: "Fehler 1" },
      { busy: true, error: "Fehler 2" },
      { busy: false, error: "Fehler 3" },
    ]);
  });

  it("lädt nach einer Pause von selbst weiter und hat beim zweiten Versuch Erfolg", async () => {
    let calls = 0;
    const fetchMock = vi.fn(async () => {
      calls += 1;
      return calls === 1 ? errorResponse(500, "vorübergehend") : tileResponse();
    });
    vi.stubGlobal("fetch", fetchMock);

    const renderer = new FakeRenderer();
    const changed = vi.fn();
    const loader = new TileLoader(renderer, tileUrl, { width: 2048, height: 2048 }, changed);

    loader.request([tileA]);
    await flush();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(renderer.has("0/0/0")).toBe(false);
    expect(loader.busy).toBe(true);
    expect(loader.error).toBe("vorübergehend");

    await vi.advanceTimersByTimeAsync(499);
    await flush();
    expect(fetchMock).toHaveBeenCalledTimes(1);

    await vi.advanceTimersByTimeAsync(1);
    await flush();
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(renderer.has("0/0/0")).toBe(true);
    expect(loader.busy).toBe(false);
    expect(loader.error).toBeNull();
    expect(changed).toHaveBeenCalledTimes(2);
  });

  it("hält busy und error über zwei Kacheln hinweg korrekt", async () => {
    const pending = new Map<string, Deferred<FakeResponse>>();
    const fetchMock = vi.fn((url: string) => {
      const next = deferred<FakeResponse>();
      pending.set(url, next);
      return next.promise;
    });
    vi.stubGlobal("fetch", fetchMock);

    const renderer = new FakeRenderer();
    const loader = new TileLoader(renderer, tileUrl, { width: 4096, height: 2048 }, () => {});

    expect(loader.busy).toBe(false);
    expect(loader.error).toBeNull();

    loader.request([tileA, tileB]);
    expect(loader.busy).toBe(true);
    expect(loader.error).toBeNull();

    // Kachel A scheitert, Kachel B läuft noch.
    pending.get(tileUrl(tileA))!.resolve(errorResponse(500, "Fehler A"));
    await flush();
    expect(loader.busy).toBe(true);
    expect(loader.error).toBe("Fehler A");

    // Kachel B gelingt: error darf noch nicht verschwinden, weil A weiter offen ist.
    pending.get(tileUrl(tileB))!.resolve(tileResponse());
    await flush();
    expect(renderer.has("0/1/0")).toBe(true);
    expect(loader.busy).toBe(true);
    expect(loader.error).toBe("Fehler A");

    // Nach 0,5 s startet der zweite Versuch für A.
    await vi.advanceTimersByTimeAsync(500);
    await flush();
    expect(fetchMock).toHaveBeenCalledTimes(3);
    expect(loader.busy).toBe(true);
    expect(loader.error).toBe("Fehler A");

    // Zweiter Versuch für A gelingt: jetzt verschwinden busy und error.
    pending.get(tileUrl(tileA))!.resolve(tileResponse());
    await flush();
    expect(renderer.has("0/0/0")).toBe(true);
    expect(loader.busy).toBe(false);
    expect(loader.error).toBeNull();

    // Kachel C fällt aus der Wunschliste heraus, bevor die Pause um ist: kein weiterer Versuch, kein Fehler.
    loader.request([tileB, tileC]);
    pending.get(tileUrl(tileC))!.resolve(errorResponse(500, "Fehler C"));
    await flush();
    expect(loader.busy).toBe(true);
    expect(loader.error).toBe("Fehler C");

    loader.request([tileB]);
    expect(loader.busy).toBe(false);
    expect(loader.error).toBeNull();

    const beforeWait = fetchMock.mock.calls.length;
    await vi.advanceTimersByTimeAsync(5000);
    await flush();
    expect(fetchMock).toHaveBeenCalledTimes(beforeWait);
  });

  it("setzt bei 409 stale, bricht laufende Anfragen und Pausen ab und meldet genau einmal changed()", async () => {
    const signals = new Map<string, AbortSignal | undefined>();
    const pending = new Map<string, Deferred<FakeResponse>>();
    const fetchMock = vi.fn((url: string, init?: { signal?: AbortSignal }) => {
      signals.set(url, init?.signal);
      const next = deferred<FakeResponse>();
      init?.signal?.addEventListener("abort", () => next.reject(new DOMException("Aborted", "AbortError")));
      pending.set(url, next);
      return next.promise;
    });
    vi.stubGlobal("fetch", fetchMock);

    const renderer = new FakeRenderer();
    let changedCalls = 0;
    const loader = new TileLoader(renderer, tileUrl, { width: 4096, height: 2048 }, () => {
      changedCalls += 1;
      if (loader.stale) loader.request([tileA, tileB, tileC]);
    });

    loader.request([tileA, tileB, tileC]);
    // Kachel A in die Pause schicken.
    pending.get(tileUrl(tileA))!.resolve(errorResponse(500, "erstmal kaputt"));
    await flush();
    changedCalls = 0;

    // Kachel B liefert 409, während Kachel C noch läuft und Kachel A in der Pause wartet.
    pending.get(tileUrl(tileB))!.resolve(errorResponse(409, "Datei geändert"));
    await flush();

    expect(loader.stale).toBe(true);
    expect(loader.busy).toBe(false);
    expect(loader.error).toBeNull();
    expect(signals.get(tileUrl(tileC))?.aborted).toBe(true);
    expect(changedCalls).toBe(1);

    const callsAt409 = fetchMock.mock.calls.length;
    loader.request([tileA, tileB, tileC]);
    await vi.advanceTimersByTimeAsync(10_000);
    await flush();
    expect(fetchMock).toHaveBeenCalledTimes(callsAt409);
    expect(changedCalls).toBe(1);
  });

  it("beendet bei dispose() auch wartende Pausen", async () => {
    const fetchMock = vi.fn(async () => errorResponse(500, "kaputt"));
    vi.stubGlobal("fetch", fetchMock);

    const renderer = new FakeRenderer();
    const changed = vi.fn();
    const loader = new TileLoader(renderer, tileUrl, { width: 2048, height: 2048 }, changed);

    loader.request([tileA]);
    await flush();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(loader.busy).toBe(true);

    await vi.advanceTimersByTimeAsync(200);
    loader.dispose();
    expect(loader.busy).toBe(false);

    await vi.advanceTimersByTimeAsync(10_000);
    await flush();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(changed).toHaveBeenCalledTimes(1);
  });

  it("zählt abgebrochene Anfragen durch eine neue Wunschliste nie als Fehler", async () => {
    let failA = false;
    const signals: (AbortSignal | undefined)[] = [];
    const fetchMock = vi.fn((url: string, init?: { signal?: AbortSignal }) => {
      signals.push(init?.signal);
      if (url === tileUrl(tileB)) return Promise.resolve(tileResponse());
      if (failA) return Promise.resolve(errorResponse(500, "echter Fehler"));
      const next = deferred<FakeResponse>();
      init?.signal?.addEventListener("abort", () => next.reject(new DOMException("Aborted", "AbortError")));
      return next.promise;
    });
    vi.stubGlobal("fetch", fetchMock);

    const renderer = new FakeRenderer();
    const changed = vi.fn();
    const loader = new TileLoader(renderer, tileUrl, { width: 4096, height: 2048 }, changed);

    loader.request([tileA]);
    expect(fetchMock).toHaveBeenCalledTimes(1);

    // Neue Wunschliste bricht Kachel A ab.
    loader.request([tileB]);
    expect(signals[0]?.aborted).toBe(true);
    await flush();
    expect(loader.error).toBeNull();
    expect(loader.busy).toBe(false);
    expect(renderer.has("0/1/0")).toBe(true);
    expect(changed).toHaveBeenCalledTimes(1);

    // Später erneut angefordert, hat Kachel A noch alle drei Versuche frei.
    failA = true;
    const callsBefore = fetchMock.mock.calls.length;
    loader.request([tileA]);
    await flush();
    await vi.advanceTimersByTimeAsync(500);
    await flush();
    await vi.advanceTimersByTimeAsync(2000);
    await flush();
    expect(fetchMock.mock.calls.length - callsBefore).toBe(3);
    expect(loader.busy).toBe(false);
    expect(loader.error).toBe("echter Fehler");
  });
});
