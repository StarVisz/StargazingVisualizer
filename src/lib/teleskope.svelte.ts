import * as api from "./api";
import { app } from "./app.svelte";
import { S30_PRO, type FieldOfView, type FramePlan } from "./planung/rahmen";

/** Vorlage eines Teleskops (crates/astro-plan/src/scope.rs) */
interface RawScope {
  id: string;
  maker: "zwo" | "dwarflab";
  name: string;
  fieldDeg: [width: number, height: number];
  dualBand: boolean;
  /** `card`: meldet sich nicht als Laufwerk, die App liest die Speicherkarte */
  connection: "drive" | "card";
  /** App, in die eigene Ziele eingetragen werden */
  app: string;
  tested: boolean;
}

export interface ScopeView {
  all: RawScope[];
  own: string[];
  active: string;
  chosen: boolean;
}

export interface Scope extends RawScope {
  field: FieldOfView;
}

/** Bis Dezember 2026 kannte die App nur dieses, und solange die Vorlagen nicht geladen sind, gilt es auch. */
const FALLBACK: Scope = {
  id: "s30pro",
  maker: "zwo",
  name: "Seestar S30 Pro",
  fieldDeg: [S30_PRO.width, S30_PRO.height],
  field: S30_PRO,
  dualBand: true,
  connection: "drive",
  app: "Seestar-App",
  tested: true,
};

const withField = (raw: RawScope): Scope => ({ ...raw, field: { width: raw.fieldDeg[0], height: raw.fieldDeg[1] } });

/** Teleskope des Nutzers. Eines ist aktiv, danach richten sich Planung, Zielbilder und neue Ausschnitte. */
class Scopes {
  all = $state.raw<Scope[]>([FALLBACK]);
  own = $state.raw<Scope[]>([FALLBACK]);
  active = $state.raw<Scope>(FALLBACK);
  /** Der Nutzer hat selbst gewählt */
  chosen = $state(false);
  /** Steigt mit jeder Änderung, die Planung rechnet dann neu */
  revision = $state(0);

  #take(view: ScopeView) {
    this.all = view.all.map(withField);
    this.own = this.all.filter((one) => view.own.includes(one.id));
    this.active = this.byId(view.active);
    this.chosen = view.chosen;
    this.revision += 1;
  }

  async load() {
    const view = await app.attempt(api.getScopes);
    if (view) this.#take(view);
  }

  async choose(own: string[], active: string) {
    const view = await app.attempt(() => api.setScopes(own, active));
    if (view) this.#take(view);
  }

  /** Ohne oder mit unbekannter Kennung das S30 Pro. Immer das Objekt aus `all`, damit Vergleiche stimmen. */
  byId(id: string | undefined): Scope {
    const find = (wanted: string | undefined) => this.all.find((one) => one.id === wanted);
    return find(id) ?? find(FALLBACK.id) ?? FALLBACK;
  }

  /** Teleskop, für das ein Ausschnitt geplant ist */
  ofPlan(plan: FramePlan): Scope {
    return this.byId(plan.scope);
  }

  /** `2,2° × 3,9°` */
  fieldText(scope: Scope): string {
    const degrees = (value: number) => `${value.toLocaleString("de-DE", { minimumFractionDigits: 1, maximumFractionDigits: 1 })}°`;
    return `${degrees(scope.field.width)} × ${degrees(scope.field.height)}`;
  }
}

export const scopes = new Scopes();

/** Größte Fläche im Seitenverhältnis des Bildfelds, die in `width` × `height` Pixel passt */
export function fit(field: FieldOfView, width: number, height: number): [width: number, height: number] {
  const scale = Math.min(width / field.width, height / field.height);
  return [Math.round(field.width * scale), Math.round(field.height * scale)];
}
