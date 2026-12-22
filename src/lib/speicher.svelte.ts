import * as api from "./api";
import { app } from "./app.svelte";
import { planner } from "./planner.svelte";
import { rejectedIn } from "./speicher";
import type { ArchiveOffer, CleanupOffer, JobsView, RestoreOffer, RootStatus, StorageOverview } from "./types";

/** Daten des Bereichs „Speicher“. Bleiben beim Wechsel zwischen den Bereichen stehen, damit er sofort da ist. */
class StorageData {
  overview = $state.raw<StorageOverview | null>(null);
  roots = $state.raw<RootStatus[]>([]);
  offers = $state.raw<{ archive: ArchiveOffer[]; restore: RestoreOffer[] } | null>(null);
  cleanup = $state.raw<CleanupOffer[] | null>(null);
  searching = $state(false);
  jobs = $state.raw<JobsView | null>(null);
  /** Zählen die Anfragen: Nach einem Auftrag folgt gleich das Einlesen, und eine ältere Antwort kann später kommen. */
  #loading = 0;
  #loadingJobs = 0;
  #again = false;

  async load() {
    const turn = ++this.#loading;
    const [overview, offers, roots] = await Promise.all([
      app.attempt(api.getStorage),
      app.attempt(api.archiveOffers),
      app.attempt(api.getRoots),
    ]);
    if (turn !== this.#loading) return;
    this.overview = overview ?? this.overview;
    this.offers = offers ?? this.offers;
    this.roots = roots ?? this.roots;
  }

  async loadJobs() {
    const turn = ++this.#loadingJobs;
    const jobs = await app.attempt(api.jobList);
    if (jobs && turn === this.#loadingJobs) this.jobs = jobs;
  }

  /**
   * Sucht Überflüssiges: liest `process`-Ordner und einige FITS-Köpfe, meist unter einer Sekunde. Die Übersicht sucht von
   * selbst (`loud` falsch), dann stört ein Fehler nicht. Wird während der Suche noch einmal gesucht, hat sich der Index
   * geändert: Dann gilt erst das Ergebnis eines zweiten Durchgangs.
   */
  async search(loud = true) {
    if (app.archiveRunning) return;
    this.#again = this.searching;
    if (this.searching) return;
    this.searching = true;
    let found: CleanupOffer[] | undefined;
    do {
      this.#again = false;
      found = loud ? await app.attempt(api.cleanupOffers) : await api.cleanupOffers().catch(() => undefined);
    } while (this.#again && !app.archiveRunning);
    this.cleanup = found ?? null;
    this.searching = false;
  }
}

export const storageData = new StorageData();

/** Öffnet den Plan zum Archivieren eines oder mehrerer lights-Ordner. */
export function archive(offers: ArchiveOffer[], onstarted?: () => void) {
  const single = offers.length === 1;
  return planner.open(
    (rejected, target) =>
      api.planArchive(offers.map((offer) => ({ lightSetId: offer.lightSetId, target: single ? target : null, rejected }))),
    { rejected: rejectedIn(offers), retarget: single, onstarted },
  );
}

export const restore = (offer: RestoreOffer) => planner.open(() => api.planRestore(offer.lightSetId));
