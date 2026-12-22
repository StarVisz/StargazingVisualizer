import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { FrameLoop } from "./bildschleife";

const FRAME = 10;
let waiting = new Map<number, () => void>();
let count = 0;

/** Lässt `ms` vergehen, alle 10 ms kommt ein Bild. Liefert, wie viele wirklich gezeichnet wurden. */
function pass(ms: number): number {
  const before = count;
  for (let at = 0; at < ms; at += FRAME) {
    vi.advanceTimersByTime(FRAME);
    const due = [...waiting.values()];
    waiting.clear();
    for (const one of due) one();
  }
  return count - before;
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "performance"] });
  waiting = new Map();
  count = 0;
  let last = 0;
  vi.stubGlobal("requestAnimationFrame", (callback: () => void) => (waiting.set(++last, callback), last));
  vi.stubGlobal("cancelAnimationFrame", (id: number) => waiting.delete(id));
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const counted = (more: () => boolean = () => false) => new FrameLoop(() => (count++, more()));

test("läuft nach dem Start kurz weiter und schläft dann ein", () => {
  const loop = counted();
  loop.start();
  expect(pass(500)).toBeGreaterThan(45);
  expect(pass(300)).toBeLessThanOrEqual(2);
  // Im Schlaf bleibt ein Bild je Sekunde.
  pass(200);
  expect(pass(10_000)).toBe(10);
});

test("läuft weiter, solange das Bild noch eins verlangt", () => {
  let busy = true;
  const loop = counted(() => busy);
  loop.start();
  expect(pass(5000)).toBe(500);
  busy = false;
  pass(100);
  expect(pass(5000)).toBeLessThanOrEqual(6);
});

test("wacht aus dem Schlaf mit dem nächsten Bild auf", () => {
  const loop = counted();
  loop.start();
  pass(1250);
  expect(pass(100)).toBe(0);
  loop.wake();
  expect(pass(FRAME)).toBe(1);
});

test("viele Weckrufe ergeben nur ein Bild", () => {
  const loop = counted();
  loop.start();
  for (let i = 0; i < 5; i++) loop.wake();
  expect(pass(FRAME)).toBe(1);
});

test("ein Weckruf während des Zeichnens verlängert, ohne doppelt zu zeichnen", () => {
  let calls = 0;
  const loop: FrameLoop = new FrameLoop(() => {
    count++;
    if (++calls === 3) loop.wake();
    return false;
  });
  loop.start();
  expect(pass(300)).toBe(30);
});

test("angehalten kommt kein Bild, auch nicht durch einen Weckruf", () => {
  const loop = counted(() => true);
  loop.start();
  pass(100);
  loop.stop();
  loop.wake();
  expect(pass(5000)).toBe(0);
  loop.start();
  expect(pass(100)).toBe(10);
});

test("anhalten im Bild selbst wirkt sofort", () => {
  const loop: FrameLoop = new FrameLoop(() => {
    count++;
    loop.stop();
    return true;
  });
  loop.start();
  expect(pass(3000)).toBe(1);
});

test("ein Fehler in einem Bild hält die Schleife nicht an", () => {
  let broken = true;
  const loop = counted(() => {
    if (broken) throw new Error("kaputt");
    return false;
  });
  loop.start();
  expect(() => pass(FRAME)).toThrow("kaputt");
  broken = false;
  expect(pass(50)).toBe(5);
});
