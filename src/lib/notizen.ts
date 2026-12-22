// Notiz eines Projekts oder eines Eintrags der Merkliste: Der Entwurf speichert sich selbst, und kein Nachladen überschreibt ihn. Ohne Svelte, damit die
// Reihenfolge von Tippen, Speichern und Nachladen testbar bleibt.

export interface NoteView {
  text: string;
  /** `open`: noch nicht gespeichert. `failed`: Speichern misslang, der Text steht nur hier. */
  state: "saved" | "open" | "failed";
  problem: string | null;
}

type Show = (view: NoteView) => void;

/** Je Notiz höchstens ein Entwurf: der einer offenen Seite, oder einer, der sich beim Verlassen nicht speichern ließ. */
const drafts = new Map<string, NoteDraft>();

/**
 * Entwurf zu einer Notiz. `owner` ist die Kennung des Projekts oder `merkliste-<Kennung>`. Liegt noch ein ungespeicherter
 * da, geht es mit ihm weiter: Zwei überschrieben sich gegenseitig.
 */
export function openDraft(owner: number | string, save: (text: string) => Promise<void>, show: Show): NoteDraft {
  const key = String(owner);
  const draft = drafts.get(key) ?? new NoteDraft(save, () => drafts.delete(key));
  drafts.set(key, draft);
  draft.attach(show);
  return draft;
}

/** Speichert alles Offene, etwa vor dem Schließen der App. `false`, wenn etwas nicht gespeichert ist. */
export async function flushNotes(): Promise<boolean> {
  return (await Promise.all([...drafts.values()].map((draft) => draft.flush()))).every(Boolean);
}

/** Wartezeit nach dem letzten Tastendruck. */
const DELAY = 800;

export class NoteDraft {
  #text = "";
  #saved = "";
  #problem: string | null = null;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #saving: Promise<void> | null = null;
  /** Steigt am Anfang und Ende jedes Speicherns. Was davor angefragt wurde, kann den alten Text enthalten. */
  #turn = 0;
  /** Anzeige der offenen Seite. */
  #show: Show | null = null;

  constructor(
    private readonly save: (text: string) => Promise<void>,
    /** Niemand zeigt den Entwurf mehr, und alles ist gespeichert. */
    private readonly finished: () => void,
  ) {}

  attach(show: Show) {
    this.#show = show;
    this.#changed();
  }

  /** Vor dem Laden merken und der Antwort mitgeben. */
  get ticket(): number {
    return this.#turn;
  }

  /** Stand aus dem Index. Ein ungespeicherter Entwurf bleibt, und eine überholte Antwort gilt nicht. */
  loaded(text: string, ticket: number) {
    if (ticket !== this.#turn || this.#text !== this.#saved) return;
    this.#text = text;
    this.#saved = text;
    this.#changed();
  }

  edit(text: string) {
    this.#text = text;
    clearTimeout(this.#timer);
    if (text !== this.#saved) this.#timer = setTimeout(() => void this.flush(), DELAY);
    else this.#problem = null;
    this.#changed();
  }

  /** Speichert sofort. Liefert, ob der letzte Stand gespeichert ist, auch was währenddessen noch dazukam. */
  async flush(): Promise<boolean> {
    clearTimeout(this.#timer);
    for (;;) {
      // Eins nach dem anderen: Überholten sich zwei Aufrufe, bliebe der ältere Text stehen.
      while (this.#saving) await this.#saving;
      if (this.#text === this.#saved) break;
      await this.#saveOnce(this.#text);
      if (this.#problem !== null) return false;
    }
    this.#problem = null;
    this.#changed();
    if (!this.#show) this.finished();
    return true;
  }

  async #saveOnce(text: string) {
    this.#turn += 1;
    this.#saving = this.save(text).then(
      () => {
        this.#saved = text;
        this.#problem = null;
      },
      (error) => {
        this.#problem = String(error);
      },
    );
    await this.#saving;
    this.#saving = null;
    this.#turn += 1;
    this.#changed();
  }

  /** Grund, aus dem der letzte Versuch misslang. */
  get problem(): string | null {
    return this.#problem;
  }

  /** Die Seite schließt sich. Misslingt das Speichern, bleibt der Entwurf für einen neuen Versuch erhalten. */
  leave(): Promise<boolean> {
    this.#show = null;
    return this.flush();
  }

  #changed() {
    const state = this.#problem !== null ? "failed" : this.#text === this.#saved ? "saved" : "open";
    this.#show?.({ text: this.#text, state, problem: this.#problem });
  }
}
