// Milchstraße und Sterne holen, bis sie da sind: Ein kurzer Netzaussetzer beim ersten Öffnen darf den Himmel nicht bis zum
// nächsten Programmstart leer lassen.

/** Abstand zum vorigen Versuch, danach bleibt es beim letzten Wert. */
export const WAITS_MS = [15_000, 30_000, 60_000, 120_000, 300_000];

export class Retry {
  #tries = 0;
  #last = 0;

  /** Der erste Versuch ist sofort fällig. */
  due(now: number): boolean {
    return this.#tries === 0 || now - this.#last >= WAITS_MS[Math.min(this.#tries, WAITS_MS.length) - 1]!;
  }

  started(now: number): void {
    this.#tries += 1;
    this.#last = now;
  }

  /** Das Internet ist wieder da oder der Nutzer will es noch einmal wissen: nicht länger warten. */
  reset(): void {
    this.#tries = 0;
  }
}

/** Ein Teil des Himmels, der sich nicht zeigen lässt, und warum */
export interface Missing {
  what: string;
  reason: string;
}

/**
 * „Milchstraße fehlt noch.“, dahinter der Grund. Fehlen die Dateien, zählt nur der Fehler beim Laden. Sind sie da und
 * lassen sich nicht öffnen, steht er dahinter, falls auch das neue Laden scheiterte.
 */
export function missingText(missing: Missing[], dataReady: boolean, problem: string | null): string {
  const names = missing.map(({ what }) => what).join(" und ");
  const reasons = [...(dataReady ? missing.map(({ reason }) => reason) : []), ...(problem ? [problem] : [])];
  return [`${names} ${missing.length > 1 ? "fehlen" : "fehlt"} noch.`, ...new Set(reasons)].join(" ");
}

/** Die Datei liegt nicht auf der Platte. Eine kleinere Fassung davon gibt es dann auch nicht. */
export class NotThere extends Error {}

/** Breiten der Milchstraße: die Datei selbst, dann verkleinerte Fassungen, die Rust rechnet (`src-tauri/src/sky.rs`). */
const MILKY_WAY_WIDTHS = [8192, 4096, 2048];

/**
 * Zeigt die Milchstraße in der größten Fassung, die dieser PC schafft: 8192 × 4096 Pixel brauchen ausgepackt 130 MB, daran
 * scheitern manche. `limit` ist die Breite, die die Grafikkarte höchstens nimmt. `show` öffnet das Bild, bringt es auf die
 * Grafikkarte und wirft, wenn eins davon nicht geht.
 */
export async function largestMilkyWay(limit: number, show: (query: string) => Promise<void>): Promise<void> {
  let first: unknown;
  for (const width of MILKY_WAY_WIDTHS) {
    if (width > limit && width > 2048) continue;
    try {
      return await show(width === 8192 ? "" : `?breite=${width}`);
    } catch (error) {
      if (error instanceof NotThere) throw error;
      console.warn(`Milchstraße mit ${width} Pixeln:`, error);
      first ??= error;
    }
  }
  throw new Error(`Das Bild lässt sich auf diesem PC nicht öffnen (${first instanceof Error ? first.message : String(first)}).`);
}
