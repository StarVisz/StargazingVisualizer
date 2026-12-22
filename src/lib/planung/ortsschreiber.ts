// Schreibt Angaben zu Standorten streng nacheinander. Ohne Reihe überholten sich schnelle Klicks, und weil sich beim
// Verschieben die Kennung ändert, träfe eine wartende Änderung einen Standort, den es nicht mehr gibt.

import type { PlaceCard, PlaceSettings } from "./types";

type Known = Pick<PlaceCard, "id" | "name" | "roof" | "directions">;

export interface PlaceStore {
  save(id: number, settings: PlaceSettings): Promise<unknown>;
  /** Neue Kennung, `undefined` nach einem Fehler */
  move(id: number, latitude: number, longitude: number): Promise<number | undefined>;
}

export class PlaceWriter {
  #store: PlaceStore;
  #queue: Promise<unknown> = Promise.resolve();
  /** Noch nicht gespeicherte Angaben je Standort. Weitere Klicks bauen darauf auf. */
  #wanted = new Map<number, PlaceSettings>();
  /** Alte Kennung → neue Kennung nach dem Verschieben */
  #moved = new Map<number, number>();

  constructor(store: PlaceStore) {
    this.#store = store;
  }

  /** Heutige Kennung eines Standorts, auch wenn er inzwischen verschoben wurde */
  current(id: number): number {
    let now = id;
    for (let next = this.#moved.get(now); next !== undefined; next = this.#moved.get(now)) now = next;
    return now;
  }

  /** Angaben, die noch gespeichert werden */
  pending(id: number): PlaceSettings | undefined {
    return this.#wanted.get(this.current(id));
  }

  /** Reiht etwas ein. Ein Fehler hält die Reihe nicht auf. */
  run<T>(action: () => Promise<T>): Promise<T> {
    const result = this.#queue.then(action);
    this.#queue = result.catch(() => undefined);
    return result;
  }

  /** Merkt eine Änderung sofort und speichert sie, sobald sie an der Reihe ist. `true`, wenn wirklich geschrieben wurde. */
  change(card: Known, changes: Partial<PlaceSettings>): Promise<boolean> {
    const id = this.current(card.id);
    const before = this.#wanted.get(id) ?? { name: card.name, roof: card.roof, directions: card.directions };
    const settings: PlaceSettings = { ...before, ...changes };
    this.#wanted.set(id, settings);
    return this.run(async () => {
      const now = this.current(id);
      // Ein späterer Klick hat schon alles, auch diese Änderung.
      if (this.#wanted.get(now) !== settings) return false;
      try {
        await this.#store.save(now, settings);
      } finally {
        if (this.#wanted.get(now) === settings) this.#wanted.delete(now);
      }
      return true;
    });
  }

  /** Verschiebt einen Standort. Wartende Änderungen ziehen mit. Gibt die neue Kennung zurück. */
  move(id: number, latitude: number, longitude: number): Promise<number | undefined> {
    return this.run(async () => {
      const from = this.current(id);
      const next = await this.#store.move(from, latitude, longitude);
      if (next === undefined || next === from) return next;
      // Die Datenbank vergibt freie Kennungen neu, eine alte Weiterleitung darf dann nicht mehr gelten.
      this.#moved.delete(next);
      this.#moved.set(from, next);
      const waiting = this.#wanted.get(from);
      if (waiting) {
        this.#wanted.delete(from);
        this.#wanted.set(next, waiting);
      }
      return next;
    });
  }

  /** Ein neuer Standort kann eine früher benutzte Kennung bekommen. */
  added(id: number) {
    this.#moved.delete(id);
  }

  removed(id: number) {
    this.#wanted.delete(id);
  }
}
