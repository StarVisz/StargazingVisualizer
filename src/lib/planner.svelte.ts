import { ask } from "@tauri-apps/plugin-dialog";
import * as api from "./api";
import { app } from "./app.svelte";
import { cancelText } from "./auftraege";
import type { PlanView, RejectedChoice } from "./types";

interface Options {
  /** Aussortierte Aufnahmen neben den gewählten Ordnern. Der Dialog fragt, ob sie mitgehen oder in den Papierkorb. */
  rejected?: { files: number; bytes: number } | null;
  /** Das Ziel lässt sich ändern (nur beim Archivieren eines einzelnen Ordners). */
  retarget?: boolean;
  /** Läuft nach dem Start, z. B. um eine Ansicht zu schließen. */
  onstarted?: () => void;
}

type Make = (choice: RejectedChoice, target: string | null) => Promise<PlanView>;

/** Plan-Dialog vor jedem Auftrag: erst zeigen, was passiert, dann starten. Einer für die ganze App. */
class Planner {
  plan = $state.raw<PlanView | null>(null);
  options = $state.raw<Options>({});
  choice = $state<RejectedChoice>("take");
  busy = $state(false);
  #make: Make | null = null;
  #target: string | null = null;
  /** Zählt Anfragen und Schließen. Eine Antwort von davor öffnet den Dialog nicht mehr. */
  #turn = 0;
  #starting = false;

  /** Plant und öffnet den Dialog. */
  async open(make: Make, options: Options = {}) {
    await this.#ask(make, options, "take", null);
  }

  /** Plant und startet sofort, wenn nichts dagegen spricht. Sonst zeigt der Dialog, woran es liegt. */
  async run(make: () => Promise<PlanView>, options: Options = {}) {
    const plan = await this.#ask(make, options, "take", null);
    if (!plan) return;
    const ready = plan.files > 0 && !plan.problems.length && plan.parts.every((part) => !part.problems.length);
    if (ready) await this.start();
  }

  /** Plant mit anderer Auswahl neu. */
  async change(choice: RejectedChoice) {
    if (this.#make) await this.#ask(this.#make, this.options, choice, this.#target);
  }

  async retarget(target: string) {
    if (this.#make) await this.#ask(this.#make, this.options, this.choice, target);
  }

  /** Übernimmt Auswahl und Ziel erst mit dem Plan dazu: Scheitert er, zeigt der Dialog weiter, was wirklich startet. */
  async #ask(make: Make, options: Options, choice: RejectedChoice, target: string | null) {
    const turn = ++this.#turn;
    this.busy = true;
    const plan = await app.attempt(() => make(choice, target));
    if (turn !== this.#turn) return undefined;
    this.busy = false;
    if (!plan) return undefined;
    this.#make = make;
    this.#target = target;
    this.options = options;
    this.choice = choice;
    this.plan = plan;
    return plan;
  }

  async start() {
    const plan = this.plan;
    if (!plan || this.busy) return;
    this.busy = true;
    this.#starting = true;
    const ids = await app.launch(() => api.startJob(plan.token));
    this.#starting = false;
    this.busy = false;
    if (!ids) return;
    this.plan = null;
    app.jobRevision += 1;
    this.options.onstarted?.();
  }

  close() {
    // Der Auftrag startet schon, Schließen hielte ihn nicht mehr auf.
    if (this.#starting) return;
    this.#turn += 1;
    this.busy = false;
    this.plan = null;
  }
}

export const planner = new Planner();

/** Fragt nach und bricht dann den laufenden Auftrag samt Rest der Reihe ab. */
export async function cancelRunning() {
  const progress = app.archiveProgress;
  if (!progress) return;
  const sure = await ask(cancelText(progress), {
    title: "Auftrag abbrechen?",
    kind: "warning",
    okLabel: "Abbrechen",
    cancelLabel: "Weiterlaufen lassen",
  });
  if (sure) await app.attempt(api.cancelJob);
}
