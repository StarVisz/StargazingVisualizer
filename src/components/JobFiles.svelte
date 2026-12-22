<script lang="ts">
  import { jobFiles } from "../lib/api";
  import { app } from "../lib/app.svelte";
  import { bytes } from "../lib/format";
  import type { FileState, JobFile, JobSummary } from "../lib/types";

  interface Props {
    job: JobSummary;
    onclose: () => void;
  }

  let { job, onclose }: Props = $props();
  let files = $state.raw<JobFile[] | null>(null);

  $effect(() => {
    void app.attempt(() => jobFiles(job.id)).then((result) => (files = result ?? []));
  });

  const LABELS: Record<FileState, string> = {
    pending: "offen",
    same: "lag schon am Ziel",
    conflict: "anderer Inhalt am Ziel",
    skipped: "ausgelassen",
    copying: "beim Kopieren unterbrochen",
    verified: "kopiert und geprüft",
    deleting: "beim Löschen unterbrochen",
    deleted: "verschoben",
    kept: "geblieben",
    removing: "Kopie wird entfernt",
    removed: "Kopie entfernt",
    confirmed: "verglichen, gleich",
    recycling: "geht in den Papierkorb",
    recycled: "im Papierkorb",
    moving: "beim Verschieben unterbrochen",
    moved: "verschoben",
  };
  function onkeydown(event: KeyboardEvent) {
    if (event.key !== "Escape") return;
    event.stopPropagation();
    onclose();
  }

  // Beim Aussortieren entfernt Abbrechen nichts, es legt zurück.
  const label = (state: FileState) =>
    job.kind === "sort" && (state === "removing" || state === "removed") ? "zurückgelegt" : LABELS[state];
</script>

<svelte:window onkeydowncapture={onkeydown} />

<div class="hintergrund" role="presentation" onclick={(event) => event.target === event.currentTarget && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="liste-titel">
    <h2 id="liste-titel">{job.title}</h2>
    {#if job.message}<p class="meldung">{job.message}</p>{/if}
    {#if files}
      <ul>
        {#each files as file (file.relPath)}
          <li class:auffaellig={file.message !== null}>
            <span class="code">{file.relPath}</span>
            <span class="zahl leise">{bytes(file.size)}</span>
            <span class="zustand">{label(file.state)}</span>
            {#if file.message}<span class="grund">{file.message}</span>{/if}
          </li>
        {/each}
      </ul>
    {:else}
      <p class="leise">Wird geladen …</p>
    {/if}
    <div class="knoepfe"><button class="knopf" onclick={onclose}>Schließen</button></div>
  </div>
</div>

<style>
  .hintergrund {
    position: fixed;
    inset: 0;
    z-index: 20;
    display: grid;
    place-items: center;
    background: rgb(8 10 17 / 72%);
  }

  .dialog {
    display: flex;
    flex-direction: column;
    width: min(860px, calc(100vw - 48px));
    max-height: calc(100vh - 80px);
    padding: 26px 30px 22px;
    border: 1px solid var(--linie-hell);
    border-radius: 8px;
    background: var(--flaeche-hell);
    box-shadow: 0 20px 60px rgb(0 0 0 / 55%);
    user-select: text;
  }

  h2 {
    margin-bottom: 10px;
    font: 400 22px/1.25 var(--serif);
  }

  .meldung {
    margin-bottom: 14px;
    color: var(--grau);
    font-size: 13px;
  }

  ul {
    overflow-y: auto;
    border-top: 1px solid var(--linie);
  }

  li {
    display: grid;
    grid-template-columns: 1fr 90px 190px;
    gap: 2px 14px;
    padding: 6px 0;
    border-bottom: 1px solid var(--linie);
    font-size: 12.5px;
  }

  .leise {
    color: var(--grau);
    text-align: right;
  }

  .zustand {
    color: var(--grau);
  }

  .auffaellig .zustand {
    color: var(--gold);
  }

  .grund {
    grid-column: 1 / -1;
    color: var(--creme);
  }

  .knoepfe {
    display: flex;
    justify-content: flex-end;
    margin-top: 16px;
  }
</style>
