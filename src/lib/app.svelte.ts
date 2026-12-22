import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask } from "@tauri-apps/plugin-dialog";
import * as api from "./api";
import { queueMessage } from "./auftraege";
import { reviewList } from "./durchsicht";
import { frameCount, integer } from "./format";
import { withNotice, type Notice } from "./hinweise";
import { flushNotes } from "./notizen";
import type { FramePlan } from "./planung/rahmen";
import { posters } from "./poster/speicher";
import { assess, type Flag } from "./quality";
import { scopes } from "./teleskope.svelte";
import { credit } from "./teilen/autor.svelte";
import type { JobEnd, JobProgress, Project, QualityEnd, QualityProgress, QueueEnd, ScanProgress, ScanReport } from "./types";

export type Area = "bibliothek" | "himmel" | "planung" | "statistik" | "speicher" | "einstellungen";
/** Abschnitt der Einstellungen, zu dem gesprungen wird */
export type SettingsSection =
  | "teleskop"
  | "ordner"
  | "standorte"
  | "wetter"
  | "zielzeiten"
  | "copyright"
  | "himmel"
  | "einlesen"
  | "quellen"
  | "version";
export type StorageTab = "uebersicht" | "archiv" | "aufraeumen" | "duplikate" | "verlauf";

/** Stelle am Himmel, zu der die Ansicht fliegen soll. */
export interface SkyPlace {
  ra: number;
  dec: number;
  fov: number;
  label: string;
}

/** Bildausschnitt, der gerade im Himmel geplant wird. */
export interface Framing {
  /** Eintrag der Merkliste, `null` solange er noch nicht gemerkt ist */
  wishId: number | null;
  objectId: string | null;
  title: string;
  code: string | null;
  plan: FramePlan;
}

/** Gemeinsamer Zustand der Oberfläche. */
class AppState {
  area = $state<Area>("bibliothek");
  projectId = $state<number | null>(null);
  /** Durchsicht auffälliger (oder schon aussortierter) Einzelaufnahmen, `night` grenzt auf eine Nacht ein. */
  review = $state.raw<{ projectId: number; flag: Flag | null; night: string | null; rejected: boolean } | null>(null);
  /** „Vom Seestar holen“ ist offen (Bereich Bibliothek). */
  importing = $state(false);
  storageTab = $state<StorageTab>("uebersicht");
  /** Die Übersicht der Tastenkürzel ist offen. */
  keysShown = $state(false);
  /** Das Suchfeld der sichtbaren Ansicht soll den Cursor bekommen. Die Ansicht setzt es zurück. */
  searching = $state(false);
  /** Die Einstellungen rollen beim Öffnen dorthin */
  settingsSection = $state<SettingsSection | null>(null);
  projects = $state.raw<Project[]>([]);
  loaded = $state(false);
  /** Steigt nach jedem Einlesen. Bereiche laden ihre Daten dann neu. */
  revision = $state(0);
  scanning = $state(false);
  progress = $state.raw<ScanProgress | null>(null);
  report = $state.raw<ScanReport | null>(null);
  catalogReady = $state(true);
  catalogLoading = $state(false);
  catalogProgress = $state.raw<{ done: number; total: number } | null>(null);
  /** Der Himmel bleibt nach dem ersten Öffnen geladen, damit Rückkehr sofort geht. */
  skyOpened = $state(false);
  /** Projekt oder Stelle, zu der der Himmel springen soll („Am Himmel zeigen“). */
  skyTarget = $state<{ projectId: number } | SkyPlace | null>(null);
  framing = $state.raw<Framing | null>(null);
  skyProgress = $state.raw<{ done: number; total: number } | null>(null);
  /** Milchstraße und Sterne werden gerade geprüft oder geladen. */
  skyLoading = $state(false);
  /** Warum Milchstraße und Sterne zuletzt nicht zu laden waren, `null` ohne Fehler. */
  skyProblem = $state<string | null>(null);
  /** Steigt, sobald Milchstraße und Sternkatalog fertig geladen sind. */
  skyDataRevision = $state(0);
  /** Ein Auftrag läuft (Archivieren, Zurückholen, Aufräumen, Aussortieren, Holen). */
  archiveRunning = $state(false);
  archiveProgress = $state.raw<JobProgress | null>(null);
  /** Steigt am Ende jeder Auftragsreihe, der Bereich „Speicher“ lädt dann neu. */
  archiveRevision = $state(0);
  /** Steigt nach jedem einzelnen Auftrag einer Reihe. */
  jobRevision = $state(0);
  /** Laufende Qualitätsmessung von Einzelaufnahmen. */
  qualityProgress = $state.raw<QualityProgress | null>(null);
  /** Steigt am Ende jeder Messung, die Projektseite lädt dann die Werte neu. */
  qualityRevision = $state(0);
  /** Hinweise unten rechts, der neueste zuletzt. */
  notices = $state.raw<Notice[]>([]);

  #lastNotice = 0;
  #lastRefresh = 0;
  #scanStarted = 0;
  #qualityTimer: ReturnType<typeof setTimeout> | undefined;
  #recheckTimer: ReturnType<typeof setTimeout> | undefined;
  /** Zuletzt gemeldete unlesbare Ordner. Dieselben nennt der Abgleich nicht bei jedem Fensterwechsel neu. */
  #unread = "";
  /** Stiller Abgleich im Hintergrund. Er wird erst sichtbar, wenn es wirklich etwas zu lesen gibt. */
  #quiet = false;

  async start() {
    await Promise.all([
      listen<ScanProgress>("scan-progress", ({ payload }) => {
        if (this.#quiet && performance.now() - this.#scanStarted < 600) return;
        this.scanning = true;
        this.progress = payload;
        this.#refreshWhileScanning();
      }),
      listen<ScanReport>("scan-finished", ({ payload }) => {
        this.report = payload;
        this.#follow(payload.merged);
        void this.#scanEnded().then(() => {
          this.#tellReopened(payload.reopened);
          this.#tellUnread(payload.unread);
        });
      }),
      listen<string>("scan-failed", ({ payload }) => {
        this.say(`Einlesen abgebrochen: ${payload}`);
        void this.#scanEnded();
      }),
      listen<{ done: number; total: number }>("katalog-fortschritt", ({ payload }) => {
        this.catalogLoading = true;
        this.catalogProgress = payload;
      }),
      listen("katalog-fertig", () => {
        this.catalogLoading = false;
        this.catalogProgress = null;
        this.catalogReady = true;
        void this.refresh();
      }),
      listen<string>("katalog-fehler", ({ payload }) => {
        this.catalogLoading = false;
        this.catalogProgress = null;
        this.say(`Kataloge nicht geladen: ${payload}`);
      }),
      listen<{ done: number; total: number }>("himmel-fortschritt", ({ payload }) => {
        this.skyProgress = payload;
      }),
      listen("himmel-fertig", () => {
        this.skyProgress = null;
        this.skyLoading = false;
        this.skyProblem = null;
        this.skyDataRevision += 1;
      }),
      listen<string>("himmel-fehler", ({ payload }) => {
        this.skyProgress = null;
        this.skyLoading = false;
        // Der Himmel versucht es weiter und zeigt den Grund in seiner Ecke. Hier einmal genügt.
        if (this.skyProblem === null) this.say(`Milchstraße und Sterne nicht geladen: ${payload}`);
        this.skyProblem = payload;
      }),
      listen<JobProgress>("archiv-fortschritt", ({ payload }) => {
        this.archiveRunning = true;
        this.archiveProgress = payload;
      }),
      listen<QualityProgress>("qualitaet-fortschritt", ({ payload }) => {
        this.qualityProgress = payload;
      }),
      listen<QualityEnd>("qualitaet-ende", ({ payload }) => {
        this.qualityRevision += 1;
        if (payload.paused) {
          // Macht nur kurz Platz für das Einlesen: Die Anzeige bleibt stehen, sonst flackerte sie. Aber nicht ungeprüft.
          if (this.archiveRunning) this.qualityProgress = null;
          else this.#checkQuality();
          return;
        }
        this.qualityProgress = null;
        if (payload.automatic && !payload.failed) {
          void this.#showConspicuous(payload);
          return;
        }
        if (payload.failed > 0) {
          const files = payload.failed === 1 ? "1 Aufnahme ließ" : `${integer(payload.failed)} Aufnahmen ließen`;
          this.say(`${files} sich nicht messen. ${payload.message ?? ""}`.trim());
        } else if (payload.cancelled) {
          const are = payload.measured === 1 ? "ist" : "sind";
          this.say(`Messung abgebrochen, ${frameCount(payload.measured)} ${are} gemessen.`, "info");
        }
      }),
      listen<JobEnd>("archiv-auftrag", () => {
        this.jobRevision += 1;
      }),
      listen<QueueEnd>("archiv-ende", ({ payload }) => {
        this.archiveRunning = false;
        this.archiveProgress = null;
        this.archiveRevision += 1;
        const { text, fine, left } = queueMessage(payload);
        const list = { label: "Ansehen", run: () => this.openStorage("verlauf") };
        if (text) this.say(text, fine ? "info" : "fehler", left ? list : undefined);
      }),
      listen<{ solved: string[]; failed: string[] }>("koordinaten-neu", ({ payload }) => {
        void this.refresh();
        this.#tellSolved(payload);
      }),
    ]);
    posters.onproblem = (text) => this.say(text);
    await getCurrentWindow().onCloseRequested(async (event) => {
      // Felder speichern beim Verlassen, auch wenn das Fenster direkt aus einem heraus geschlossen wird.
      if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
      await credit.save();
      if (!(await flushNotes())) {
        const close = await ask(
          "Eine Notiz ließ sich nicht speichern und geht beim Schließen verloren. Die Projektseite zeigt den Grund.",
          { title: "Notiz nicht gespeichert", kind: "warning", okLabel: "Trotzdem schließen", cancelLabel: "Zurück" },
        );
        if (!close) return event.preventDefault();
      }
      if (!(await posters.flush())) {
        const close = await ask("Die letzte Änderung am Jahresposter ließ sich nicht speichern und geht beim Schließen verloren.", {
          title: "Jahresposter nicht gespeichert",
          kind: "warning",
          okLabel: "Trotzdem schließen",
          cancelLabel: "Zurück",
        });
        if (!close) return event.preventDefault();
      }
      if (!this.archiveRunning) return;
      const close = await ask(
        "Ein Auftrag läuft gerade. Schließt du die App jetzt, hält er an. Beim nächsten Start lässt er sich fortsetzen oder verwerfen, deine Dateien bleiben dabei sicher.",
        { title: "Auftrag läuft", kind: "warning", okLabel: "Trotzdem schließen", cancelLabel: "Weiterlaufen lassen" },
      );
      if (!close) event.preventDefault();
    });
    this.qualityProgress = await api.qualityStatus().catch(() => null);
    const jobs = await api.jobList().catch(() => null);
    if (jobs) {
      this.archiveRunning = jobs.running;
      this.archiveProgress = jobs.progress;
    }
    const status = await api.scanStatus();
    this.catalogReady = status.catalogReady;
    this.catalogLoading = status.catalogLoading;
    this.report = status.lastReport;
    await this.refresh();
    if (!status.catalogReady && !status.catalogLoading) void this.loadCatalogs();
    await this.scan();
  }

  /** Geht eine angehaltene Messung doch nicht weiter, etwa weil nichts mehr zu messen ist, meldet das niemand. */
  #checkQuality() {
    clearTimeout(this.#qualityTimer);
    this.#qualityTimer = setTimeout(async () => {
      const before = this.qualityRevision;
      const status = await api.qualityStatus().catch(() => null);
      if (before === this.qualityRevision) this.qualityProgress = status;
    }, 1500);
  }

  /**
   * Startet eine Auftragsreihe. Eine kurze ist fertig, bevor die Antwort hier ankommt. „Läuft“ darf dann nicht mehr
   * gesetzt werden: Es käme kein Ende mehr, das es zurücknimmt.
   */
  async launch<T>(action: () => Promise<T>): Promise<T | undefined> {
    const before = this.archiveRevision;
    const result = await this.attempt(action);
    if (result !== undefined && before === this.archiveRevision) this.archiveRunning = true;
    return result;
  }

  /** Lädt fehlende Objektkataloge (rund 380 MB). Ohne Internet bleibt die App ohne Objektnamen benutzbar. */
  async loadCatalogs() {
    this.catalogLoading = true;
    await this.attempt(api.downloadCatalogs);
  }

  /** Beim ersten Einlesen füllt sich die Bibliothek nach und nach, statt minutenlang leer zu bleiben. */
  #refreshWhileScanning() {
    if (performance.now() - this.#lastRefresh > 5000) void this.refresh();
  }

  #scanEnded(): Promise<void> {
    this.#quiet = false;
    this.scanning = false;
    this.progress = null;
    return this.refresh();
  }

  /** Das Einlesen hat Projekte zusammengelegt: Eine offene Seite zeigt danach das verbliebene. */
  #follow(merged: ScanReport["merged"]) {
    for (const { from, into } of merged) {
      if (this.projectId === from) this.projectId = into;
      if (this.review?.projectId === from) this.review = { ...this.review, projectId: into };
    }
  }

  /** Neue Aufnahmen haben abgeschlossene Projekte wieder geöffnet. */
  #tellReopened(ids: number[]) {
    const names = this.projects.filter((project) => ids.includes(project.id)).map((project) => title(project).name);
    if (names.length) this.say(`Wegen neuer Aufnahmen wieder offen: ${names.join(", ")}.`, "info");
  }

  #tellUnread(paths: string[]) {
    const key = paths.join("|");
    if (key === this.#unread) return;
    this.#unread = key;
    if (!paths.length) return;
    const what = paths.length === 1 ? `${paths[0]} ließ` : `${integer(paths.length)} Ordner ließen`;
    this.say(`${what} sich nicht vollständig lesen. In der App bleibt dort alles, wie es war.`, "fehler", {
      label: "Ansehen",
      run: () => this.open("einstellungen"),
    });
  }

  /** Überschriebene Bilder hat die App selbst neu gelöst. */
  #tellSolved({ solved, failed }: { solved: string[]; failed: string[] }) {
    const list = (names: string[]) =>
      names.length <= 3 ? names.join(", ") : `${names.slice(0, 2).join(", ")} und ${integer(names.length - 2)} weitere`;
    if (solved.length) this.say(`Himmelskoordinaten neu bestimmt: ${list(solved)}.`, "info");
    if (failed.length) {
      const what = failed.length === 1 ? "das überschriebene Bild nicht neu einordnen ließ" : "die überschriebenen Bilder nicht neu einordnen ließen";
      this.say(`Ohne Himmelskoordinaten, weil sich ${what}: ${list(failed)}.`, "info");
    }
  }

  async refresh() {
    this.#lastRefresh = performance.now();
    try {
      const projects = await api.listProjects();
      const gone = (id: number) => this.projects.some((entry) => entry.id === id) && !projects.some((entry) => entry.id === id);
      // Die Seite eines verschwundenen Projekts bliebe leer und ohne Weg zurück.
      if (this.projectId !== null && gone(this.projectId)) {
        this.projectId = null;
        this.review = null;
      }
      this.projects = projects;
      this.revision += 1;
    } catch (error) {
      this.say(String(error));
    } finally {
      this.loaded = true;
    }
  }

  /** Liest neu ein, mit Fortschritt und Knopf zum Abbrechen. `force` liest auch Unverändertes. */
  scan(force = false) {
    return this.#beginScan(force, false);
  }

  async #beginScan(force: boolean, quiet: boolean) {
    this.#scanStarted = performance.now();
    // Will der Nutzer es selbst, wird auch ein stiller Abgleich sichtbar, der gerade läuft.
    this.#quiet = quiet;
    if (!quiet) this.scanning = true;
    const result = await this.attempt(() => api.startScan(force));
    if (result === "started" || result === "running") return;
    this.#quiet = false;
    this.scanning = false;
    if (result === "blocked" && !quiet) {
      this.say("Eingelesen wird, sobald der laufende Auftrag fertig ist.", "info");
    }
  }

  /** Beim Zurückkehren ins Fenster nachsehen, ob sich in den Ordnern etwas geändert hat. */
  async checkForChanges() {
    if (!this.loaded || this.scanning || performance.now() - this.#scanStarted < 30_000) return;
    await this.#beginScan(false, true);
  }

  /** Eine offene Datei ist nicht mehr die, die der Index kennt: gleich neu einlesen, aber höchstens alle drei Sekunden. */
  fileChanged() {
    clearTimeout(this.#recheckTimer);
    // Ein laufendes Einlesen kann an der Datei schon vorbei sein, deshalb danach noch einmal.
    const wait = this.scanning ? 1000 : Math.max(0, 3000 - (performance.now() - this.#scanStarted));
    this.#recheckTimer = setTimeout(() => {
      if (this.scanning) this.fileChanged();
      else void this.#beginScan(false, true);
    }, wait);
  }

  open(area: Area) {
    this.area = area;
    this.projectId = null;
    this.review = null;
    this.importing = false;
    if (area === "himmel") this.skyOpened = true;
  }

  /** Springt in die Suche: im Himmel in dessen Feld, sonst in das der Bibliothek. */
  search() {
    if (this.area !== "himmel" || this.projectId !== null) this.open("bibliothek");
    this.searching = true;
  }

  openProject(id: number) {
    this.review = null;
    this.projectId = id;
  }

  openStorage(tab: StorageTab) {
    this.storageTab = tab;
    this.open("speicher");
  }

  openSettings(section: SettingsSection) {
    this.settingsSection = section;
    this.open("einstellungen");
  }

  openImport() {
    this.open("bibliothek");
    this.importing = true;
  }

  /** Öffnet die Durchsicht. Schließen führt zum Projekt. */
  openReview(projectId: number, options: { flag?: Flag; night?: string; rejected?: boolean } = {}) {
    this.projectId = projectId;
    this.review = {
      projectId,
      flag: options.flag ?? null,
      night: options.night ?? null,
      rejected: options.rejected ?? false,
    };
  }

  /** Nach einer Messung, die die App von selbst gestartet hat: auffällige Aufnahmen anbieten. */
  async #showConspicuous(end: QualityEnd) {
    if (end.cancelled || !end.projects.length) return;
    const answers = await Promise.allSettled(
      end.projects.map(async (id) => ({ id, count: reviewList(assess(await api.projectQuality(id))).length })),
    );
    const found = answers.flatMap((answer) => (answer.status === "fulfilled" ? [answer.value] : []));
    // Was gerade durchgesehen wird, steht schon auf dem Schirm.
    const odd = found
      .filter((entry) => entry.count > 0 && entry.id !== this.review?.projectId)
      .toSorted((a, b) => b.count - a.count);
    // Ohne alle Antworten wäre „keine davon auffällig“ eine Entwarnung, die niemand geprüft hat.
    const unchecked = answers.length - found.length;
    if (unchecked > 0) {
      const where = unchecked === 1 ? "1 Projekt" : `${integer(unchecked)} Projekten`;
      this.say(`Ob unter den neuen Aufnahmen auffällige sind, ließ sich bei ${where} nicht prüfen.`);
    }
    const measured = `${frameCount(end.measured)} gemessen`;
    const first = odd[0];
    if (!first) {
      if (!this.review && unchecked === 0) this.say(`${measured}, keine davon auffällig.`, "info");
      return;
    }
    const names = odd.slice(0, 3).map(({ id, count }) => {
      const project = this.projects.find((entry) => entry.id === id);
      return `${project ? title(project).name : "ein Projekt"} (${integer(count)})`;
    });
    const more = odd.length - names.length;
    const rest = more === 0 ? "" : more === 1 ? " und 1 weiteres Projekt" : ` und ${integer(more)} weitere Projekte`;
    this.say(`${measured}. Auffällig: ${names.join(", ")}${rest}.`, "info", {
      label: "Durchsehen",
      run: () => this.openReview(first.id),
    });
  }

  /** Öffnet den Himmel beim Hauptbild eines Projekts. */
  showOnSky(projectId: number) {
    this.skyTarget = { projectId };
    this.open("himmel");
  }

  /** Öffnet den Himmel an einer Stelle und hebt sie kurz hervor. */
  showPlaceOnSky(place: SkyPlace) {
    this.framing = null;
    this.skyTarget = place;
    this.open("himmel");
  }

  /** Öffnet den Himmel zum Planen eines Bildausschnitts. */
  planFrame(framing: Framing) {
    this.framing = framing;
    const [ra, dec] = framing.plan.center;
    // Genug Himmel ringsum, dass sich der Rahmen verschieben lässt
    const { width, height } = scopes.ofPlan(framing.plan).field;
    const span = Math.max(framing.plan.columns * width, framing.plan.rows * height);
    this.skyTarget = { ra, dec, fov: Math.min(60, span * 2.6), label: "" };
    this.open("himmel");
  }

  /** Führt etwas aus und zeigt einen Fehler als Hinweis an. */
  async attempt<T>(action: () => Promise<T>): Promise<T | undefined> {
    try {
      return await action();
    } catch (error) {
      this.say(String(error));
      return undefined;
    }
  }

  /** Zeigt einen Hinweis unten rechts, Fehler mit rotem, Erfolge mit goldenem Rand. */
  say(text: string, kind: Notice["kind"] = "fehler", action?: Notice["action"]) {
    const id = ++this.#lastNotice;
    this.notices = withNotice(this.notices, { id, text, kind, action });
    if (!action) setTimeout(() => this.dismiss(id), 8000);
  }

  dismiss(id: number) {
    this.notices = this.notices.filter((notice) => notice.id !== id);
  }
}

export const app = new AppState();

/** Name, Art und Kennung eines Projekts für Überschriften. */
export function title(project: Pick<Project, "name" | "title" | "kind" | "object">) {
  const { object, kind } = project;
  const solar = kind === "solarsystem";
  const automatic = solar
    ? (SOLAR_NAMES[project.name.toLowerCase()] ?? folderName(project.name))
    : (object?.name ?? (folderName(project.name, object?.code) || object?.code || project.name));
  const name = project.title ?? automatic;
  return {
    name,
    automatic,
    kind: solar ? "Sonnensystem" : (object?.kindLabel ?? "Himmelsaufnahme"),
    code: object && object.code !== name ? object.code : null,
  };
}

/** „LeoTriplet_M65“ wird zu „Leo Triplet“. Die Katalognummer steht ohnehin daneben. */
function folderName(name: string, code = ""): string {
  const compact = (text: string) => text.toLowerCase().replace(/[^a-z0-9]/g, "");
  return name
    .split("_")
    .filter((part) => !code || compact(part) !== compact(code))
    .join(" ")
    .replace(/([a-zäöüß])([A-ZÄÖÜ])/g, "$1 $2")
    .trim();
}

const SOLAR_NAMES: Record<string, string> = {
  moon: "Mond",
  sun: "Sonne",
  jupiter: "Jupiter",
  saturn: "Saturn",
  mars: "Mars",
  venus: "Venus",
  solareclipse: "Sonnenfinsternis",
  solareclipsevideo: "Sonnenfinsternis (Video)",
};
