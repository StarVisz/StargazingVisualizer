<script lang="ts">
  import { ask } from "@tauri-apps/plugin-dialog";
  import * as api from "../../lib/api";
  import { app } from "../../lib/app.svelte";
  import { PHASE_LABELS, STATE_LABELS, canDiscard, share } from "../../lib/auftraege";
  import { bytes, fileCount, integer } from "../../lib/format";
  import { cancelRunning } from "../../lib/planner.svelte";
  import { storageData } from "../../lib/speicher.svelte";
  import type { JobSummary } from "../../lib/types";

  let { onlist }: { onlist: (job: JobSummary) => void } = $props();

  let busy = $state(false);

  const progress = $derived(app.archiveProgress);
  const all = $derived(storageData.jobs?.open ?? []);
  /** Älteste zuerst, so laufen sie auch. */
  const open = $derived(all.filter((job) => job.id !== progress?.job).toSorted((a, b) => a.id - b.id));
  const waiting = $derived(open.filter((job) => job.state === "planned"));
  const stopped = $derived(open.filter((job) => job.state !== "planned"));
  const resumable = $derived(open.filter((job) => job.state !== "conflict"));
  const blocked = $derived(busy || app.archiveRunning);

  /** Beim Kopieren zählt jede Datei doppelt (kopieren und zurücklesen), angezeigt wird die Datenmenge einmal. */
  const shown = (value: number) => (progress?.state === "copying" ? value / 2 : value);

  async function act(action: () => Promise<void>) {
    busy = true;
    await app.launch(async () => {
      await action();
      return true;
    });
    busy = false;
    await storageData.loadJobs();
  }

  const DISCARD: Record<JobSummary["kind"], string> = {
    move: "Was dieser Auftrag am Ziel angelegt hat, wird wieder entfernt, aber nur dort, wo die Quelle noch unverändert daliegt. Die Quelle bleibt, wie sie ist.",
    copy: "Was dieser Auftrag am Ziel angelegt hat, wird wieder entfernt. Das Archiv bleibt, wie es ist.",
    recycle: "Es wird nichts in den Papierkorb gelegt.",
    sort: "Alle Aufnahmen kommen zurück an ihren alten Platz.",
    import: "Was schon geholt und geprüft ist, bleibt. Eine halbe Kopie wird entfernt.",
  };

  async function discard(jobs: JobSummary[]) {
    const single = jobs.length === 1 ? jobs[0] : undefined;
    const sure = await ask(single ? DISCARD[single.kind] : "Von diesen Aufträgen hat noch keiner begonnen, es geht nichts verloren.", {
      title: single ? "Auftrag verwerfen?" : `${jobs.length} Aufträge verwerfen?`,
      kind: "warning",
      okLabel: "Verwerfen",
      cancelLabel: "Zurück",
    });
    if (sure) await act(() => api.discardJobs(jobs.map((job) => job.id)));
  }

</script>

{#if progress || open.length > 0}
  <section class="auftraege" aria-label="Aufträge">
    {#if progress}
      <div class="auftrag laeuft">
        <div class="zeile">
          <span class="etikett">{PHASE_LABELS[progress.state]}</span>
          <strong>{progress.title}</strong>
          {#if progress.queued > 1}<span class="leise zahl">{progress.position} von {progress.queued}</span>{/if}
          <button class="knopf" disabled={progress.state === "cancelling"} onclick={cancelRunning}>Abbrechen</button>
        </div>
        {#if progress.state !== "cancelling"}
          <div class="balken"><i style:width={`${share(progress) * 100}%`}></i></div>
          <p class="leise zahl">
            {integer(progress.filesDone)} von {fileCount(progress.filesTotal)}
            {#if progress.bytesTotal > 0}· {bytes(shown(progress.bytesDone))} von {bytes(shown(progress.bytesTotal))}{/if}
            {#if progress.current}· <span class="code">{progress.current}</span>{/if}
          </p>
        {/if}
        {#if waiting.length > 0 && progress.position < progress.queued}
          <p class="leise danach">
            Danach: {waiting
              .slice(0, 3)
              .map((job) => job.title)
              .join(" · ")}{waiting.length > 4 ? ` und ${waiting.length - 3} weitere` : waiting.length === 4 ? " und 1 weiterer" : ""}
          </p>
        {/if}
      </div>
    {/if}

    {#each stopped as job (job.id)}
      <div class="auftrag" class:frage={job.state === "conflict"}>
        <div class="zeile">
          <span class="etikett">{STATE_LABELS[job.state]}</span>
          <strong>{job.title}</strong>
          {#if job.state === "conflict"}
            <button class="knopf" disabled={blocked} onclick={() => act(() => api.skipConflicts(job.id))}>
              Diese Dateien auslassen
            </button>
          {:else}
            <button class="knopf" disabled={blocked} onclick={() => act(() => api.resumeJobs([job.id]))}>
              {job.state === "cancelling" ? "Abbrechen fortsetzen" : "Fortsetzen"}
            </button>
          {/if}
          {#if canDiscard(job)}
            <button class="knopf" disabled={blocked} onclick={() => discard([job])}>Verwerfen</button>
          {/if}
          <button class="knopf" onclick={() => onlist(job)}>Liste</button>
        </div>
        {#if job.message}<p class="meldung">{job.message}</p>{/if}
      </div>
    {/each}

    {#if waiting.length > 0 && !app.archiveRunning}
      <div class="auftrag">
        <div class="zeile">
          <span class="etikett">{STATE_LABELS.planned}</span>
          <strong>
            {waiting.length === 1 ? waiting[0]!.title : `${waiting.length} Aufträge, zusammen ${bytes(waiting.reduce((sum, job) => sum + job.bytes, 0))}`}
          </strong>
          <button class="knopf" disabled={blocked} onclick={() => act(() => api.resumeJobs(waiting.map((job) => job.id)))}>
            {waiting.length === 1 ? "Starten" : "Alle starten"}
          </button>
          <button class="knopf" disabled={blocked} onclick={() => discard(waiting)}>Verwerfen</button>
        </div>
        {#each waiting as job (job.id)}
          {#if waiting.length > 1 || job.message}
            <p class="meldung">{waiting.length > 1 ? job.title : ""}{waiting.length > 1 && job.message ? ": " : ""}{job.message ?? ""}</p>
          {/if}
        {/each}
      </div>
    {/if}

    {#if resumable.length > 1 && stopped.length > 0 && waiting.length > 0 && !app.archiveRunning}
      <button class="knopf haupt alle" disabled={blocked} onclick={() => act(() => api.resumeJobs(resumable.map((job) => job.id)))}>
        Alle {resumable.length} der Reihe nach fortsetzen
      </button>
    {/if}
  </section>
{/if}

<style>
  .auftraege {
    display: grid;
    gap: 12px;
    margin-bottom: 28px;
  }

  .auftrag {
    padding: 14px 18px;
    border: 1px solid var(--linie-hell);
    border-left: 3px solid var(--grau-dunkel);
    border-radius: 6px;
    background: var(--flaeche);
  }

  .auftrag.laeuft {
    border-left-color: var(--gold);
  }

  .auftrag.frage {
    border-left-color: var(--rot);
  }

  .zeile {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px 14px;
  }

  .zeile strong {
    flex: 1 1 260px;
    font-weight: 500;
  }

  .leise {
    color: var(--grau);
    font-size: 12.5px;
  }

  .danach,
  .meldung {
    margin-top: 6px;
  }

  .meldung {
    color: var(--grau);
    font-size: 13px;
    user-select: text;
  }

  .balken {
    height: 6px;
    margin: 12px 0 8px;
    overflow: hidden;
    border-radius: 3px;
    background: var(--flaeche-hell);
  }

  .balken i {
    display: block;
    height: 100%;
    background: var(--gold);
    transition: width 0.3s;
  }

  .alle {
    justify-self: end;
  }
</style>
