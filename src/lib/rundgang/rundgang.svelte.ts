import { app } from "../app.svelte";
import { plan } from "../planung/planung.svelte";
import { type Step, type Tour, type TourId, tourFor, TOURS } from "./schritte";

const KEY = "rundgang";

interface Memory {
  /** Rundgänge, die gezeigt oder abgelehnt wurden */
  seen: TourId[];
  /** Die Ersteinrichtung ist abgeschlossen oder übersprungen */
  setUp: boolean;
}

function read(): Memory {
  try {
    const stored = JSON.parse(localStorage.getItem(KEY) ?? "{}") as Partial<Memory>;
    return { seen: Array.isArray(stored.seen) ? stored.seen.filter((id) => id in TOURS) : [], setUp: stored.setUp === true };
  } catch {
    return { seen: [], setUp: false };
  }
}

/** Erste sichtbare Stelle zu einem Schritt. Verdeckte Ansichten bleiben im Dokument, zählen aber nicht. */
export function findTarget(step: Step): HTMLElement | null {
  for (const selector of step.target ?? []) {
    for (const element of document.querySelectorAll<HTMLElement>(selector)) {
      const { width, height } = element.getBoundingClientRect();
      if (width > 0 && height > 0 && element.checkVisibility({ visibilityProperty: true })) return element;
    }
  }
  return null;
}

const frame = () => new Promise((resolve) => requestAnimationFrame(resolve));

/** Führung durch die App: Hauptrundgang, eine kurze je Bereich, und die Ersteinrichtung davor. */
class Guide {
  tour = $state.raw<Tour | null>(null);
  index = $state(0);
  target = $state.raw<HTMLElement | null>(null);
  /** Ersteinrichtung ist offen */
  settingUp = $state(false);
  /** Bereich, dessen Führung gerade angeboten wird */
  offered = $state<TourId | null>(null);
  #memory = $state.raw<Memory>(read());
  /** Zählt Schritte, damit ein langsamer Bereich nicht einen späteren Schritt überschreibt */
  #turn = 0;
  /** Ein Schritt wird gerade gesucht. Weitere Tastendrücke zählen so lange nicht, sonst begänne die Suche immer neu. */
  #moving = false;

  get step(): Step | null {
    return this.tour?.steps[this.index] ?? null;
  }

  get last(): boolean {
    return this.tour !== null && this.index === this.tour.steps.length - 1;
  }

  #remember(changes: Partial<Memory>) {
    this.#memory = { ...this.#memory, ...changes };
    localStorage.setItem(KEY, JSON.stringify(this.#memory));
  }

  #markSeen(id: TourId) {
    if (!this.#memory.seen.includes(id)) this.#remember({ seen: [...this.#memory.seen, id] });
  }

  /**
   * Nach dem Start der App. Ohne eingerichteten Ordner beginnt die Ersteinrichtung. Wer schon Projekte hat, bekommt den
   * Rundgang nur einmal angeboten.
   */
  begin(hasFolders: boolean) {
    if (this.#memory.setUp) return;
    if (!hasFolders) {
      this.settingUp = true;
      return;
    }
    this.#remember({ setUp: true });
    app.say("Neu: ein kurzer Rundgang durch die App. Du findest ihn jederzeit hinter dem Fragezeichen oben rechts.", "info", {
      label: "Rundgang starten",
      run: () => void this.start("haupt"),
    });
  }

  finishSetup(tour: boolean) {
    this.settingUp = false;
    this.#remember({ setUp: true });
    if (tour) void this.start("haupt");
  }

  /** Bietet die Führung eines Bereichs an, wenn er zum ersten Mal offen ist. Nur wer den Hauptrundgang kennt, wird gefragt. */
  visit() {
    this.offered = null;
    if (this.tour || this.settingUp || app.review || app.importing) return;
    const id = tourFor(app.area, app.projectId !== null);
    if (this.#memory.seen.includes("haupt") && !this.#memory.seen.includes(id)) this.offered = id;
  }

  decline() {
    if (this.offered) this.#markSeen(this.offered);
    this.offered = null;
  }

  async start(id: TourId) {
    this.offered = null;
    // Sonst stünde bis zum ersten Schritt kurz der letzte des vorigen Rundgangs da.
    this.index = 0;
    this.target = null;
    this.tour = TOURS[id];
    this.#markSeen(id);
    if (!(await this.#go(0, 1))) this.end();
  }

  next = async () => {
    if (this.#moving) return;
    if (!(await this.#go(this.index + 1, 1))) this.end();
  };

  back = async () => {
    if (!this.#moving) await this.#go(this.index - 1, -1);
  };

  end = () => {
    const main = this.tour?.id === "haupt";
    this.#turn += 1;
    this.#moving = false;
    this.tour = null;
    this.target = null;
    // Direkt nach dem Hauptrundgang nicht gleich die nächste Führung anbieten.
    if (!main) this.visit();
  };

  /** Öffnet, was der Schritt braucht, und sucht seine Stelle. Schritte ohne sichtbare Stelle werden übersprungen. */
  async #go(index: number, direction: 1 | -1): Promise<boolean> {
    const turn = ++this.#turn;
    const { tour } = this;
    this.#moving = true;
    try {
      for (let at = index; tour?.steps[at]; at += direction) {
        const step = tour.steps[at]!;
        const opened = this.#open(step);
        const target = step.target ? await this.#wait(step, turn, opened ? 1500 : 100) : null;
        if (turn !== this.#turn) return true;
        if (step.target && !target) continue;
        target?.scrollIntoView({ block: "nearest", inline: "nearest" });
        this.index = at;
        this.target = target;
        return true;
      }
      return false;
    } finally {
      if (turn === this.#turn) this.#moving = false;
    }
  }

  /** Öffnet Bereich und Reiter eines Schritts. `true`, wenn sich dadurch etwas geändert hat. */
  #open(step: Step): boolean {
    let changed = false;
    if (step.area && (app.area !== step.area || app.projectId !== null)) {
      app.open(step.area);
      changed = true;
    }
    if (step.tab === "naechte" || step.tab === "weiter" || step.tab === "merkliste") {
      changed ||= plan.tab !== step.tab;
      plan.tab = step.tab;
    } else if (step.tab) {
      changed ||= app.storageTab !== step.tab;
      app.storageTab = step.tab;
    }
    return changed;
  }

  /** Eine Ansicht braucht nach dem Öffnen einen Augenblick, bis ihre Daten da sind. */
  async #wait(step: Step, turn: number, ms: number): Promise<HTMLElement | null> {
    const until = performance.now() + ms;
    for (;;) {
      await frame();
      if (turn !== this.#turn) return null;
      const found = findTarget(step);
      if (found || performance.now() > until) return found;
    }
  }
}

export const guide = new Guide();
