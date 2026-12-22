<script lang="ts">
  import { open } from "@tauri-apps/plugin-dialog";
  import { planHeading, startLabel } from "../lib/auftraege";
  import { bytes, duration, integer } from "../lib/format";
  import { planner } from "../lib/planner.svelte";
  import { driveOf } from "../lib/speicher";
  import type { PlanPart, PlanView } from "../lib/types";

  let { plan }: { plan: PlanView } = $props();

  const first = $derived(plan.parts[0]!);
  const single = $derived(plan.parts.length === 1);
  const kinds = $derived(new Set(plan.parts.map((part) => part.kind)));
  const projects = $derived(new Set(plan.parts.map((part) => part.projectId ?? part.title)).size);
  const problems = $derived(plan.parts.filter((part) => part.problems.length));
  const ready = $derived(plan.problems.length === 0 && problems.length === 0 && plan.files > 0);
  /** Freier Platz je Ziellaufwerk. */
  const free = $derived([
    ...new Map(
      plan.parts.flatMap((part): [string, number][] =>
        part.target && part.freeBytes !== null ? [[driveOf(part.target), part.freeBytes]] : [],
      ),
    ),
  ]);
  const existing = $derived(plan.parts.reduce((sum, part) => sum + (part.kind === "sort" ? 0 : part.existing), 0));
  const rejected = $derived(planner.options.rejected ?? null);
  /** Bei einem Projekt reicht der Teil nach dem Doppelpunkt. */
  const label = (part: PlanPart) => (projects === 1 ? part.title.split(": ").slice(1).join(": ") || part.title : part.title);

  async function changeTarget() {
    const picked = await open({
      directory: true,
      title: "Zielordner für die Einzelaufnahmen",
      defaultPath: first.target ?? undefined,
    });
    if (typeof picked === "string") await planner.retarget(picked);
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.key !== "Escape") return;
    event.stopPropagation();
    planner.close();
  }
</script>

<svelte:window onkeydowncapture={onkeydown} />

<div class="hintergrund" role="presentation" onclick={(event) => event.target === event.currentTarget && planner.close()}>
  <div class="dialog" class:breit={!single} role="dialog" aria-modal="true" aria-labelledby="plan-titel">
    <h2 id="plan-titel">{planHeading(plan.parts)}</h2>

    {#if single}
      <dl class="wege">
        <dt class="etikett">{first.kind === "recycle" ? "Ort" : "Von"}</dt>
        <dd class="code">{first.source}</dd>
        {#if first.target}
          <dt class="etikett">Nach</dt>
          <dd class="code">
            {first.target}
            {#if planner.options.retarget}
              <button class="aendern" onclick={changeTarget} disabled={planner.busy}>ändern</button>
            {/if}
          </dd>
        {/if}
      </dl>
    {:else}
      <ul class="liste">
        {#each plan.parts as part, index (index)}
          <li class:fehler={part.problems.length > 0}>
            <span class="name">{label(part)}</span>
            <span class="zahl menge">{integer(part.files)}</span>
            <span class="zahl menge">{bytes(part.totalBytes)}</span>
            <span class="code weg">{part.source}{#if part.target}&nbsp;→ {part.target}{/if}</span>
            {#each part.problems as problem (problem)}<span class="dazu rot">{problem}</span>{/each}
            {#each part.notes as note (note)}<span class="dazu">{note}</span>{/each}
            {#if index === 0 && part.target && planner.options.retarget}
              <button class="aendern dazu" onclick={changeTarget} disabled={planner.busy}>Zielordner ändern</button>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}

    <div class="zahlen">
      <div><span class="etikett">Dateien</span><strong class="zahl">{integer(plan.files)}</strong></div>
      <div><span class="etikett">Größe</span><strong class="zahl">{bytes(plan.totalBytes)}</strong></div>
      {#each free as [drive, value] (drive)}
        <div>
          <span class="etikett">{free.length === 1 ? "Frei am Ziel" : `Frei auf ${drive}`}</span>
          <strong class="zahl">{bytes(value)}</strong>
        </div>
      {/each}
      {#if plan.seconds >= 5}
        <div><span class="etikett">Dauer etwa</span><strong class="zahl">{duration(plan.seconds)}</strong></div>
      {/if}
    </div>

    {#if rejected}
      <div class="aussortiert">
        <p>
          <span class="zahl">{integer(rejected.files)}</span> aussortierte {rejected.files === 1 ? "Aufnahme" : "Aufnahmen"}
          ({bytes(rejected.bytes)})
        </p>
        <div class="wahl" role="group" aria-label="Aussortierte Aufnahmen">
          <button
            class:an={planner.choice === "take"}
            aria-pressed={planner.choice === "take"}
            disabled={planner.busy}
            onclick={() => planner.change("take")}>Mit ins Archiv</button
          >
          <button
            class:an={planner.choice === "recycle"}
            aria-pressed={planner.choice === "recycle"}
            disabled={planner.busy}
            onclick={() => planner.change("recycle")}>In den Papierkorb</button
          >
        </div>
      </div>
    {/if}

    <p class="erklaerung">
      {#if kinds.has("move")}
        Jede Datei wird kopiert, von der Zielplatte zurückgelesen und mit ihrer Prüfsumme verglichen. Erst wenn alle
        Dateien eines Ordners geprüft sind, löscht die App die Quelle. Im Archivordner liegt danach eine
        Prüfsummenliste.
        {#if kinds.has("recycle")}
          Die Aussortierten gehen in den Papierkorb und lassen sich von dort wiederherstellen.
        {/if}
      {:else if kinds.has("import")}
        Jede Kopie wird zurückgelesen und geprüft. Auf dem Teleskop ändert sich nichts.
      {:else if kinds.has("copy")}
        Die Dateien werden kopiert und von der Zielplatte zurückgelesen. Das Archiv bleibt, wie es ist.
      {:else if kinds.has("sort")}
        Gelöscht wird nichts, die Dateien wechseln nur den Ordner. Unter „Speicher“ → „Verlauf“ lässt sich das
        rückgängig machen.
      {:else}
        Alles geht in den Papierkorb und lässt sich von dort wiederherstellen. Dateien mit Vergleichsdatei werden vorher
        noch einmal Byte für Byte verglichen.
      {/if}
      {#if existing > 0}
        {existing === 1 ? "1 gleichnamige Datei liegt" : `${integer(existing)} gleichnamige Dateien liegen`} schon am Ziel. Gleicher Inhalt wird übersprungen,
        {kinds.has("import") ? "anderer bleibt und wird genannt." : "bei anderem Inhalt fragt dich die App."}
      {/if}
      {#if !single && !kinds.has("sort")}
        Die Aufträge laufen nacheinander. Brichst du ab, bleibt der Rest unangetastet.
      {/if}
    </p>

    {#each plan.problems as problem (problem)}<p class="problem">{problem}</p>{/each}
    {#if single}
      {#each first.problems as problem (problem)}<p class="problem">{problem}</p>{/each}
      {#each first.notes as note (note)}<p class="notiz">{note}</p>{/each}
    {:else if problems.length}
      <p class="problem">
        {problems.length === 1 ? "Ein Auftrag kann" : `${problems.length} Aufträge können`} so nicht starten. Nimm sie aus
        der Auswahl oder löse, was rot dabeisteht.
      </p>
    {/if}

    <div class="knoepfe">
      <button class="knopf" onclick={() => planner.close()} disabled={planner.busy}>Zurück</button>
      <button class="knopf haupt" onclick={() => planner.start()} disabled={!ready || planner.busy}>
        {startLabel(plan.parts)}
      </button>
    </div>
  </div>
</div>

<style>
  .hintergrund {
    position: fixed;
    inset: 0;
    z-index: 30;
    display: grid;
    place-items: center;
    background: rgb(8 10 17 / 72%);
  }

  .dialog {
    width: min(660px, calc(100vw - 48px));
    max-height: calc(100vh - 80px);
    overflow-y: auto;
    padding: 28px 30px 24px;
    border: 1px solid var(--linie-hell);
    border-radius: 8px;
    background: var(--flaeche-hell);
    box-shadow: 0 20px 60px rgb(0 0 0 / 55%);
    user-select: text;
  }

  .dialog.breit {
    width: min(820px, calc(100vw - 48px));
  }

  h2 {
    margin-bottom: 18px;
    font: 400 24px/1.25 var(--serif);
  }

  .wege {
    display: grid;
    grid-template-columns: 64px 1fr;
    gap: 6px 12px;
    align-items: baseline;
    margin-bottom: 20px;
  }

  .wege dd {
    font-size: 12.5px;
    word-break: break-all;
  }

  .aendern {
    margin-left: 10px;
    color: var(--gold);
    font-family: var(--sans);
  }

  .liste {
    max-height: 38vh;
    margin-bottom: 20px;
    overflow-y: auto;
    border-bottom: 1px solid var(--linie);
  }

  .liste .aendern {
    margin-left: 0;
    color: var(--gold);
    text-align: left;
  }

  .liste li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 64px 84px;
    gap: 2px 14px;
    padding: 8px 12px 8px 0;
    border-top: 1px solid var(--linie);
  }

  .liste li.fehler {
    padding-left: 10px;
    border-left: 3px solid var(--rot);
  }

  .menge {
    text-align: right;
  }

  .weg,
  .dazu {
    grid-column: 1 / -1;
    overflow: hidden;
    color: var(--grau);
    font-size: 11.5px;
    text-overflow: ellipsis;
  }

  .weg {
    white-space: nowrap;
  }

  .dazu {
    font-size: 12.5px;
  }

  .rot {
    color: var(--rot);
  }

  .zahlen {
    display: flex;
    flex-wrap: wrap;
    gap: 14px 36px;
    margin-bottom: 18px;
  }

  .zahlen div {
    display: grid;
    gap: 2px;
  }

  .zahlen strong {
    font: 400 22px/1.2 var(--serif);
  }

  .aussortiert {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    margin-bottom: 16px;
    padding: 10px 0;
    border-block: 1px solid var(--linie);
  }

  .erklaerung {
    margin-bottom: 14px;
    color: var(--grau);
    font-size: 13px;
  }

  .problem,
  .notiz {
    margin-bottom: 10px;
    padding: 8px 12px;
    border-left: 3px solid var(--rot);
    border-radius: 3px;
    background: rgb(224 138 115 / 8%);
    font-size: 13px;
  }

  .notiz {
    border-left-color: var(--gold);
    background: rgb(210 174 109 / 7%);
  }

  .knoepfe {
    display: flex;
    justify-content: flex-end;
    gap: 12px;
    margin-top: 22px;
  }
</style>
