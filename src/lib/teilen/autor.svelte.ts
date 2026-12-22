// Name fürs Copyright: einmal eingetragen, gilt er für Infotafel, Poster, Vergleichs- und Galaxien-Tafel. Er steht im
// Index. Die gewählten Angaben der Infotafel sind reine Anzeige und bleiben im Speicher der WebView.
import { authorName, setAuthorName } from "../api";
import { app } from "../app.svelte";

const STORE = "infotafel";

interface Stored {
  /** Vor Version 1.0 stand hier auch der Name. */
  author?: string;
  facts?: string[];
}

function readStored(): Stored {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(STORE) ?? "{}");
    return value && typeof value === "object" ? (value as Stored) : {};
  } catch {
    return {};
  }
}

export const readFacts = (): string[] | undefined => readStored().facts;

export function saveFacts(facts: string[]): void {
  localStorage.setItem(STORE, JSON.stringify({ ...readStored(), facts }));
}

class Credit {
  name = $state("");
  /** Zuletzt in Auftrag gegeben, `null`: noch nicht geladen. Nicht erst nach dem Speichern gesetzt, sonst ginge eine
   *  Änderung verloren, die in der Zwischenzeit zum alten Wert zurückkehrt. */
  #wanted: string | null = null;
  #writes: Promise<void> = Promise.resolve();

  async load(): Promise<void> {
    const stored = await app.attempt(async () => ({ name: await authorName() }));
    if (!stored) return;
    this.#wanted ??= stored.name ?? "";
    // Den Namen aus der Zeit vor der Einstellung übernehmen, ein bewusst geleertes Feld aber leer lassen. Wer schon
    // etwas eingetippt hat, behält es.
    this.name ||= this.#wanted || (stored.name === null ? (readStored().author ?? "") : "");
    await this.save();
  }

  /** Beim Verlassen des Felds, nicht bei jedem Buchstaben. Fertig, wenn alles bis hierher gespeichert ist. */
  save(): Promise<void> {
    const name = this.name.trim();
    const before = this.#wanted;
    if (name !== (before ?? "")) {
      this.#wanted = name;
      this.#writes = this.#writes.then(async () => {
        const done = await app.attempt(() => setAuthorName(name).then(() => true));
        // Beim nächsten Verlassen des Felds noch einmal versuchen.
        if (!done && this.#wanted === name) this.#wanted = before;
      });
    }
    return this.#writes;
  }
}

export const credit = new Credit();
