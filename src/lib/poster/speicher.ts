// Speichert die Angaben zum Jahresposter: kurz nach der letzten Änderung, eins nach dem anderen, und gelesen wird erst,
// wenn nichts mehr offen ist. Sonst überholten sich zwei Aufrufe, und der ältere Stand bliebe stehen.

import { posterSettings, setPosterSettings } from "../api";
import type { PosterSettings } from "./auswahl";

/** Wartezeit nach der letzten Änderung. */
const DELAY = 500;

export class PosterStore {
  /** Noch nicht gespeicherte Angaben je Jahr. Sie verschwinden erst, wenn das Schreiben gelungen ist. */
  readonly #open = new Map<number, PosterSettings>();
  #chain: Promise<boolean> = Promise.resolve(true);
  #timer: ReturnType<typeof setTimeout> | undefined;
  /** Meldet, warum das Speichern misslang. */
  onproblem: (text: string) => void = () => undefined;

  constructor(
    private readonly read: (year: number) => Promise<unknown>,
    private readonly write: (year: number, settings: PosterSettings) => Promise<void>,
  ) {}

  set(year: number, settings: PosterSettings): void {
    this.#open.set(year, settings);
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => void this.flush(), DELAY);
  }

  /** Gespeicherte Angaben. Was sich nicht speichern ließ, gilt weiter. */
  async load(year: number): Promise<unknown> {
    await this.flush();
    return this.#open.get(year) ?? (await this.read(year));
  }

  /** Speichert alles Offene. `false`, wenn etwas nicht gespeichert ist. */
  flush(): Promise<boolean> {
    clearTimeout(this.#timer);
    this.#chain = this.#chain.then(() => this.#writeAll());
    return this.#chain;
  }

  async #writeAll(): Promise<boolean> {
    const failed = new Set<number>();
    for (;;) {
      const next = [...this.#open].find(([year]) => !failed.has(year));
      if (!next) break;
      const [year, settings] = next;
      try {
        await this.write(year, settings);
        // Kam währenddessen etwas Neues dazu, bleibt das offen und ist als Nächstes dran.
        if (this.#open.get(year) === settings) this.#open.delete(year);
      } catch (error) {
        failed.add(year);
        this.onproblem(`Die Angaben zum Jahresposter ${year} ließen sich nicht speichern: ${String(error)}`);
      }
    }
    return failed.size === 0;
  }
}

export const posters = new PosterStore(posterSettings, setPosterSettings);
