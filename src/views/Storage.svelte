<script lang="ts">
  import { untrack } from "svelte";
  import JobFiles from "../components/JobFiles.svelte";
  import StatusDialog from "../components/StatusDialog.svelte";
  import Archiv from "../components/speicher/Archiv.svelte";
  import Auftraege from "../components/speicher/Auftraege.svelte";
  import Aufraeumen from "../components/speicher/Aufraeumen.svelte";
  import Duplikate from "../components/speicher/Duplikate.svelte";
  import Uebersicht from "../components/speicher/Uebersicht.svelte";
  import Verlauf from "../components/speicher/Verlauf.svelte";
  import { app, type StorageTab } from "../lib/app.svelte";
  import { storageData } from "../lib/speicher.svelte";
  import { newSuggestions, statusHints } from "../lib/status";
  import type { JobSummary } from "../lib/types";

  const TABS: [StorageTab, string][] = [
    ["uebersicht", "Übersicht"],
    ["archiv", "Archivieren und Zurückholen"],
    ["aufraeumen", "Aufräumen"],
    ["duplikate", "Duplikate"],
    ["verlauf", "Verlauf"],
  ];
  /** „Später“ im Statusdialog gilt, bis der Nutzer ihn selbst öffnet. */
  const LATER = "status-spaeter";

  let asking = $state(false);
  let listed = $state.raw<JobSummary | null>(null);
  let chosen = $state<number[]>([]);

  $effect(() => {
    void app.revision;
    void app.archiveRevision;
    void untrack(async () => {
      await storageData.load();
      // Ohne Hinweis, falls es misslingt: Der Reiter „Aufräumen“ sucht auf Wunsch noch einmal und meldet Fehler.
      await storageData.search(false);
    });
  });

  $effect(() => {
    void app.archiveRevision;
    void app.jobRevision;
    void untrack(() => storageData.loadJobs());
  });

  // Beim allerersten Mal fragt die App von selbst, sonst hätte die Übersicht nichts vorzuschlagen.
  $effect(() => {
    if (!app.projects.length || app.projects.some((project) => project.statusMs !== null)) return;
    untrack(() => {
      const open = newSuggestions(app.projects, statusHints(app.projects, new Date()));
      if (open.length > 0 && localStorage.getItem(LATER) === null) asking = true;
    });
  });

  function closeStatus() {
    asking = false;
    localStorage.setItem(LATER, "1");
  }

  function select(lightSetIds: number[]) {
    chosen = lightSetIds;
    app.storageTab = "archiv";
  }
</script>

<div class="seite">
  <nav class="reiter" aria-label="Speicher">
    {#each TABS as [key, label] (key)}
      <button
        class:aktiv={app.storageTab === key}
        aria-current={app.storageTab === key ? "page" : undefined}
        onclick={() => (app.storageTab = key)}
      >
        {label}
      </button>
    {/each}
  </nav>

  <Auftraege onlist={(job) => (listed = job)} />

  {#if app.storageTab === "uebersicht"}
    {#if storageData.overview}
      <Uebersicht storage={storageData.overview} onstatus={() => (asking = true)} onselect={select} />
    {/if}
  {:else}
    <div class="schmal">
      {#if app.storageTab === "archiv"}
        <Archiv bind:chosen />
      {:else if app.storageTab === "aufraeumen"}
        <Aufraeumen />
      {:else if app.storageTab === "duplikate"}
        <Duplikate ontab={(tab) => (app.storageTab = tab)} />
      {:else}
        <Verlauf onlist={(job) => (listed = job)} />
      {/if}
    </div>
  {/if}
</div>

{#if asking}<StatusDialog onclose={closeStatus} />{/if}
{#if listed}<JobFiles job={listed} onclose={() => (listed = null)} />{/if}

<style>
  .seite {
    display: flex;
    flex-direction: column;
    height: 100%;
    overflow-y: auto;
    padding: 20px 28px 0;
  }

  .reiter {
    display: flex;
    flex: none;
    gap: 26px;
    margin-bottom: 22px;
    border-bottom: 1px solid var(--linie);
  }

  .reiter button {
    position: relative;
    padding: 0 0 10px;
    color: var(--grau);
  }

  .reiter button:hover,
  .reiter button.aktiv {
    color: var(--creme);
  }

  .reiter button.aktiv::after {
    content: "";
    position: absolute;
    inset: auto 0 -1px;
    height: 2px;
    background: var(--gold);
  }

  .schmal {
    width: 100%;
    max-width: 1240px;
    margin: 0 auto;
  }
</style>
