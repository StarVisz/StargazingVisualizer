import { describe, expect, it } from "vitest";
import { PlaceWriter } from "./ortsschreiber";
import type { PlaceSettings } from "./types";

const card = (id: number) => ({ id, name: null, roof: false, directions: ["learned", "learned"] as PlaceSettings["directions"] });

/** Speicher mit Verzögerung. Wie der echte lehnt er Kennungen ab, die es nicht mehr gibt. */
function store() {
  const places = new Map<number, PlaceSettings | null>([[5, null]]);
  const log: string[] = [];
  let next = 6;
  const pause = () => new Promise((resolve) => setTimeout(resolve, 2));
  return {
    places,
    log,
    save: async (id: number, settings: PlaceSettings) => {
      await pause();
      if (!places.has(id)) throw new Error(`Standort ${id} nicht gefunden`);
      places.set(id, settings);
      log.push(`save ${id}`);
    },
    move: async (id: number) => {
      await pause();
      const settings = places.get(id);
      if (settings === undefined) throw new Error(`Standort ${id} nicht gefunden`);
      places.delete(id);
      places.set(next, settings);
      log.push(`move ${id} ${next}`);
      return next++;
    },
  };
}

describe("PlaceWriter", () => {
  it("schnelle Klicks bauen aufeinander auf und werden einmal gespeichert", async () => {
    const data = store();
    const writer = new PlaceWriter(data);
    const first = writer.change(card(5), { name: "Garten" });
    const second = writer.change(card(5), { roof: true });
    expect(writer.pending(5)).toEqual({ name: "Garten", roof: true, directions: ["learned", "learned"] });
    expect(await Promise.all([first, second])).toEqual([false, true]);
    expect(data.places.get(5)).toMatchObject({ name: "Garten", roof: true });
    expect(writer.pending(5)).toBeUndefined();
  });

  it("eine Änderung während des Verschiebens landet beim verschobenen Standort", async () => {
    const data = store();
    const writer = new PlaceWriter(data);
    void writer.change(card(5), { name: "Garten" });
    const moved = writer.move(5, 50, 10);
    const late = writer.change(card(5), { roof: true });
    expect(await moved).toBe(6);
    expect(await late).toBe(true);
    expect([...data.places.keys()]).toEqual([6]);
    expect(data.places.get(6)).toMatchObject({ name: "Garten", roof: true });
    expect(writer.current(5)).toBe(6);
  });

  it("zweimal schnell verschoben folgt der neuen Kennung", async () => {
    const data = store();
    const writer = new PlaceWriter(data);
    const [first, second] = await Promise.all([writer.move(5, 50, 10), writer.move(5, 50.1, 10)]);
    expect([first, second]).toEqual([6, 7]);
    expect(data.log).toEqual(["move 5 6", "move 6 7"]);
    expect(writer.current(5)).toBe(7);
  });

  it("ein Fehler hält die Reihe nicht auf", async () => {
    const data = store();
    const writer = new PlaceWriter(data);
    await expect(writer.change(card(99), { name: "weg" })).rejects.toThrow("nicht gefunden");
    expect(writer.pending(99)).toBeUndefined();
    expect(await writer.change(card(5), { name: "da" })).toBe(true);
  });

  it("eine wieder vergebene Kennung wird nicht weitergeleitet", async () => {
    const data = store();
    const writer = new PlaceWriter(data);
    await writer.move(5, 50, 10);
    writer.added(5);
    expect(writer.current(5)).toBe(5);
  });
});
