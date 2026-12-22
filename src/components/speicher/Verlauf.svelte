<script lang="ts">
  import * as api from "../../lib/api";
  import { app } from "../../lib/app.svelte";
  import { KIND_LABELS, STATE_LABELS, canUndo } from "../../lib/auftraege";
  import { storageData } from "../../lib/speicher.svelte";
  import type { JobSummary } from "../../lib/types";

  let { onlist }: { onlist: (job: JobSummary) => void } = $props();

  let busy = $state(false);

  const history = $derived(storageData.jobs?.history ?? []);
  const when = (ms: number) => new Date(ms).toLocaleString("de-DE", { dateStyle: "medium", timeStyle: "short" });

  async function undo(job: JobSummary) {
    busy = true;
    await app.launch(() => api.undoJob(job.id));
    busy = false;
    await storageData.loadJobs();
  }
</script>

<section>
  <h2>Verlauf</h2>
  {#if history.length === 0}
    <p class="leise">Noch keine abgeschlossenen Aufträge.</p>
  {:else}
    <ul>
      {#each history as job (job.id)}
        <li class:erledigt={job.undoneBy !== null}>
          <span class="leise zahl">{when(job.finishedMs ?? job.updatedMs)}</span>
          <span class="etikett">{KIND_LABELS[job.kind]}</span>
          <span class="text">
            <strong>{job.title}</strong>
            {#if job.message}<span class="leise">{job.message}</span>{/if}
          </span>
          <span class="leise">{job.undoneBy !== null ? "Rückgängig gemacht" : STATE_LABELS[job.state]}</span>
          <span class="knoepfe">
            {#if canUndo(job)}
              <button
                class="knopf"
                disabled={busy || app.archiveRunning}
                onclick={() => undo(job)}
                title="Legt die Aufnahmen zurück an ihren alten Platz"
              >
                Rückgängig
              </button>
            {/if}
            <button class="knopf" onclick={() => onlist(job)}>Liste</button>
          </span>
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  section {
    padding-bottom: 60px;
  }

  h2 {
    margin-bottom: 12px;
    font: 400 24px/1.2 var(--serif);
  }

  .leise {
    color: var(--grau);
    font-size: 12.5px;
  }

  li {
    display: grid;
    grid-template-columns: 146px 112px minmax(0, 1fr) 130px auto;
    gap: 14px;
    align-items: center;
    padding: 10px 0;
    border-top: 1px solid var(--linie);
  }

  .erledigt .text {
    opacity: 0.6;
  }

  .text {
    display: grid;
    gap: 2px;
  }

  .text strong {
    font-weight: 500;
  }

  .knoepfe {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    min-width: 180px;
  }
</style>
