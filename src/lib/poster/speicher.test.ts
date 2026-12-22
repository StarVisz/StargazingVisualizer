import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { emptySettings, type PosterSettings } from "./auswahl";
import { PosterStore } from "./speicher";

const titled = (title: string): PosterSettings => ({ ...emptySettings(), title });

/** Index im Speicher, dessen Antworten unterschiedlich lange brauchen. */
function index(delays: number[] = []) {
  const stored = new Map<number, PosterSettings>();
  const log: string[] = [];
  const wait = () => new Promise((resolve) => setTimeout(resolve, delays.shift() ?? 0));
  let broken = false;
  return {
    stored,
    log,
    break: (value: boolean) => (broken = value),
    store: new PosterStore(
      async (year) => {
        await wait();
        log.push(`lesen ${year}`);
        return stored.get(year) ?? null;
      },
      async (year, settings) => {
        await wait();
        if (broken) throw new Error("gesperrt");
        stored.set(year, settings);
        log.push(`schreiben ${settings.title}`);
      },
    ),
  };
}

describe("Angaben zum Poster speichern", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());

  it("speichert nur den letzten Stand, kurz nach der letzten Änderung", async () => {
    const { store, log } = index();
    store.set(2026, titled("a"));
    await vi.advanceTimersByTimeAsync(400);
    store.set(2026, titled("b"));
    await vi.advanceTimersByTimeAsync(400);
    expect(log).toEqual([]);
    await vi.advanceTimersByTimeAsync(200);
    expect(log).toEqual(["schreiben b"]);
  });

  it("liest erst, wenn die offene Änderung gespeichert ist", async () => {
    const { store, log } = index([300, 0]);
    store.set(2026, titled("neu"));
    const loading = store.load(2026);
    await vi.advanceTimersByTimeAsync(1000);
    expect(((await loading) as PosterSettings).title).toBe("neu");
    expect(log).toEqual(["schreiben neu", "lesen 2026"]);
  });

  it("schreibt nacheinander, auch wenn der erste Aufruf länger braucht", async () => {
    const { store, stored, log } = index([500, 0]);
    store.set(2026, titled("eins"));
    const first = store.flush();
    await vi.advanceTimersByTimeAsync(10);
    store.set(2026, titled("zwei"));
    const second = store.flush();
    await vi.advanceTimersByTimeAsync(2000);
    expect(await Promise.all([first, second])).toEqual([true, true]);
    expect(log).toEqual(["schreiben eins", "schreiben zwei"]);
    expect(stored.get(2026)!.title).toBe("zwei");
  });

  it("behält, was sich nicht speichern ließ, und versucht es erneut", async () => {
    const { store, stored, break: breakIndex } = index();
    const problems: string[] = [];
    store.onproblem = (text) => problems.push(text);
    breakIndex(true);
    store.set(2025, titled("offen"));
    const failed = store.flush();
    await vi.advanceTimersByTimeAsync(10);
    expect(await failed).toBe(false);
    expect(problems).toHaveLength(1);
    breakIndex(false);
    const again = store.flush();
    await vi.advanceTimersByTimeAsync(10);
    expect(await again).toBe(true);
    expect(stored.get(2025)!.title).toBe("offen");
  });
});
