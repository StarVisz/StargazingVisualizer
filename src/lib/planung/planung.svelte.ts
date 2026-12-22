import * as api from "../api";
import { app } from "../app.svelte";
import { privacy } from "../orte.svelte";
import type { SkyObject } from "../types";
import type { GoalDefaults, OpenProjects, PlaceCard, PlanNight, Tonight, WeatherView, Wish, YearPlan } from "./types";

export type PlanTab = "naechte" | "weiter" | "merkliste";

/** So oft fragt eine offene Planung nach neuem Wetter. Rust lässt höchstens eine Anfrage je Stunde hinaus. */
const REFRESH_WEATHER_MS = 30 * 60_000;
/** Ältere Vorhersagen verschwinden, wenn keine neue kommt. */
const OLD_FORECAST_MS = 12 * 3_600_000;

/** So oft sieht eine offene Planung in hellen Nächten nach, ob die nächste dunkle näher gerückt ist. */
const REFRESH_BRIGHT_MS = 3_600_000;

const text = (error: unknown) => (error instanceof Error ? error.message : String(error));

/** Daten des Bereichs „Planung“. Bleiben beim Wechsel zwischen den Bereichen stehen, damit er sofort da ist. */
class PlanData {
  tab = $state<PlanTab>("naechte");
  /** Gewählter Standort, `null`: der voreingestellte */
  place = $state<number | null>(null);
  /** Gewählte Nacht, `null`: die laufende oder nächste */
  night = $state<string | null>(null);
  /** Die laufende oder nächste Nacht, wie Rust sie bestimmt hat */
  today = $state<string | null>(null);
  /** `true`, wenn ohne gewählte Nacht eine spätere vorgeschlagen wurde (helle Nächte) */
  suggested = $state(false);
  tonight = $state.raw<Tonight | null>(null);
  /** Die nächsten sieben Nächte, unabhängig von der gewählten */
  week = $state.raw<PlanNight[]>([]);
  projects = $state.raw<OpenProjects | null>(null);
  places = $state.raw<PlaceCard[]>([]);
  wishes = $state.raw<Wish[]>([]);
  /** Vorgeschlagene Zielzeiten für Projekte ohne eigene */
  goals = $state.raw<GoalDefaults | null>(null);
  weatherEnabled = $state<boolean | null>(null);
  weather = $state.raw<WeatherView | null>(null);
  /** Warum gerade keine Vorhersage zu sehen ist. Steht neben dem Wetter, nicht als Hinweis unten rechts. */
  weatherProblem = $state<string | null>(null);
  /** Warum es nichts zu planen gibt, zum Beispiel kein Standort */
  problem = $state<string | null>(null);
  loading = $state(false);
  /** Ziel, dessen Tafel in „Nächte“ offen ist (Kennung im Katalog) */
  selected = $state<string | null>(null);

  /** Zählen die Anfragen, denn beim Blättern kann eine ältere Antwort später kommen. */
  #loading = 0;
  #loadedAt = 0;
  #goalWrites: Promise<void> = Promise.resolve();
  #weather = 0;
  #weatherPlace: number | null = null;
  /** Wann zuletzt nach dem Wetter gefragt wurde */
  #weatherAsked = 0;
  #years = new Map<string, Promise<YearPlan>>();

  /** Lädt alles für den gewählten Standort und die gewählte Nacht. */
  async load() {
    const turn = ++this.#loading;
    this.#loadedAt = Date.now();
    this.loading = true;
    this.#years.clear();
    const { night } = this;
    let { place } = this;
    try {
      // Standorte und Merkliste zuerst: Sie bleiben erreichbar, auch wenn sich die Nacht nicht berechnen lässt.
      const [places, wishes, goals] = await Promise.all([api.planPlaces(), api.planWishes(), api.planGoalDefaults()]);
      if (turn !== this.#loading) return;
      this.places = places;
      this.wishes = wishes;
      this.goals = goals;
      if (place !== null && !places.some((one) => one.id === place)) {
        // Den gewählten Standort gibt es nicht mehr, dann gilt wieder der voreingestellte.
        this.place = null;
        place = null;
      }
      const [tonight, projects, week] = await Promise.all([
        api.planTonight(place, night),
        api.planProjects(place, night),
        api.planWeek(place),
      ]);
      if (turn !== this.#loading) return;
      this.tonight = tonight;
      this.projects = projects;
      this.week = week;
      this.problem = null;
      this.today = tonight.runningNight;
      this.suggested = night === null && tonight.night.night > tonight.runningNight;
      // Die gewählte Nacht ist inzwischen die laufende oder vorbei. Dann soll sie auch wieder von selbst weiterrücken.
      if (night !== null && night <= tonight.runningNight && this.night === night) this.night = null;
    } catch (error) {
      if (turn !== this.#loading) return;
      this.problem = text(error);
      if (!this.places.length) {
        this.tonight = null;
        this.projects = null;
        this.week = [];
        this.suggested = false;
      }
    } finally {
      if (turn === this.#loading) this.loading = false;
    }
  }

  /** Erst zurück zur laufenden Nacht, dann zum voreingestellten Standort, sonst noch ein Versuch. */
  reset() {
    if (this.night !== null) this.night = null;
    else if (this.place !== null) this.place = null;
    else void this.load();
  }

  /** Jede Minute, solange die Planung offen ist: nach der Morgendämmerung die nächste Nacht, dazu ein frisches Wetter. */
  tick() {
    // Ohne dunkle Nacht in dieser Woche ist die vorgeschlagene vielleicht Wochen entfernt, ihr Ende sagt dann nichts.
    const [first] = this.week;
    const over = first ? Date.now() > first.toMs : this.tonight !== null && Date.now() - this.#loadedAt > REFRESH_BRIGHT_MS;
    if (over && !this.loading) void this.load();
    if (this.weatherEnabled && (over || Date.now() - this.#weatherAsked > REFRESH_WEATHER_MS)) void this.loadWeather();
  }

  async loadWeather() {
    const turn = ++this.#weather;
    const place = this.place ?? this.places.find((one) => one.isDefault)?.id ?? null;
    // Die Wolken eines anderen Standorts sollen nicht stehen bleiben, bis die neuen da sind.
    if (place !== this.#weatherPlace) this.weather = null;
    this.#weatherPlace = place;
    this.#weatherAsked = Date.now();
    const enabled = await app.attempt(api.planWeatherEnabled);
    if (turn !== this.#weather || enabled === undefined) return;
    this.weatherEnabled = enabled;
    if (!enabled) {
      this.weather = null;
      this.weatherProblem = null;
      return;
    }
    try {
      const weather = await api.planWeather(this.place);
      if (turn !== this.#weather) return;
      this.weather = weather;
      this.weatherProblem = null;
    } catch (error) {
      if (turn !== this.#weather) return;
      // Bricht nachts die Verbindung ab, ist die Vorhersage vom Abend immer noch besser als keine.
      if (this.weather && Date.now() - this.weather.forecast.fetchedMs > OLD_FORECAST_MS) this.weather = null;
      this.weatherProblem = text(error);
    }
  }

  /** Nur die drei Vorgaben, für die Einstellungen. */
  async loadGoals() {
    this.goals = (await app.attempt(api.planGoalDefaults)) ?? this.goals;
  }

  /**
   * Ändert einzelne Vorgaben, `null` stellt die eingebauten wieder her. Nacheinander, damit zwei schnelle Änderungen
   * einander nicht mit alten Werten überschreiben.
   */
  setGoals(change: Partial<GoalDefaults> | null): Promise<void> {
    this.#goalWrites = this.#goalWrites.then(async () => {
      if (change && !this.goals) return;
      const next = change && { ...this.goals!, ...change };
      const saved = await app.attempt(() => api.planSetGoalDefaults(next));
      if (!saved) return;
      this.goals = saved;
      // Wer sofort in die Planung wechselt, hat dort sonst noch die alten Werte.
      if (app.area === "planung") void this.load();
    });
    return this.#goalWrites;
  }

  /** Liest nur den Schalter. In den Einstellungen geht dabei nichts hinaus, gefragt wird erst in der Planung. */
  async loadWeatherSetting() {
    const enabled = await app.attempt(api.planWeatherEnabled);
    if (enabled !== undefined) this.weatherEnabled = enabled;
  }

  /** Stellt den Schalter um, ohne selbst nach dem Wetter zu fragen. */
  async setWeather(enabled: boolean): Promise<boolean> {
    if ((await app.attempt(() => api.planSetWeather(enabled).then(() => true))) === undefined) return false;
    // Eine Antwort, die noch unterwegs ist, gilt nicht mehr.
    this.#weather += 1;
    this.weatherEnabled = enabled;
    this.weather = null;
    this.weatherProblem = null;
    return true;
  }

  /** Jahreskurve einer Stelle am Himmel, je Standort einmal gerechnet. */
  year(ra: number, dec: number): Promise<YearPlan> {
    const key = `${this.place} ${ra.toFixed(3)} ${dec.toFixed(3)}`;
    let plan = this.#years.get(key);
    if (!plan) {
      plan = api.planYear(this.place, ra, dec);
      // Ein Fehler soll nicht hängen bleiben.
      plan.catch(() => this.#years.delete(key));
      this.#years.set(key, plan);
    }
    return plan;
  }

  async reloadWishes() {
    const wishes = await app.attempt(api.planWishes);
    if (wishes) this.wishes = wishes;
  }

  wishFor(objectId: string | null): Wish | undefined {
    return objectId === null ? undefined : this.wishes.find((wish) => wish.objectId === objectId);
  }

  /** Merkt ein Katalogobjekt oder nimmt es wieder von der Liste. */
  async toggleWish(object: SkyObject) {
    const known = this.wishFor(object.id);
    const done = await app.attempt(() =>
      known
        ? api.planRemoveWish(known.id).then(() => true)
        : api
            .planSaveWish({
              objectId: object.id,
              title: object.name ?? object.code,
              code: object.code,
              ra: object.ra,
              dec: object.dec,
              note: null,
              frame: null,
            })
            .then(() => true),
    );
    if (done) await this.reloadWishes();
  }
}

export const plan = new PlanData();

/** Name eines Standorts, auch wenn der Nutzer noch keinen vergeben hat */
export function placeName(place: Pick<PlaceCard, "id" | "name" | "isDefault" | "distanceKm">): string {
  if (privacy.hidden) return `Standort ${plan.places.findIndex((one) => one.id === place.id) + 1}`;
  if (place.name) return place.name;
  if (place.isDefault) return "Hauptstandort";
  const km = place.distanceKm.toLocaleString("de-DE", { maximumFractionDigits: place.distanceKm < 10 ? 1 : 0 });
  return `Standort, ${km} km entfernt`;
}
