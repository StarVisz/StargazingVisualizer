<script lang="ts">
  import { previewUrl, setStatus } from "../lib/api";
  import { app, title } from "../lib/app.svelte";
  import { hintText, newSuggestions, statusHints } from "../lib/status";
  import type { Project, ProjectStatus } from "../lib/types";

  let { onclose }: { onclose: () => void } = $props();

  // Beim Öffnen einmal festhalten: Ein Einlesen im Hintergrund soll die Liste nicht unter dem Mauszeiger umsortieren.
  const hints = statusHints(app.projects, new Date());
  const suggested = new Set(newSuggestions(app.projects, hints).map((project) => project.id));
  const start = (project: Project): ProjectStatus => (suggested.has(project.id) ? "done" : project.status);
  const size = (project: Project) => project.libraryBytes + project.archiveBytes;
  /** Offene zuerst, dann die größten: Dort lohnt sich das Archivieren am meisten. */
  const projects = app.projects
    .filter((project) => project.kind !== "other")
    .toSorted((a, b) => Number(start(a) === "done") - Number(start(b) === "done") || size(b) - size(a));

  let choice = $state<Record<number, ProjectStatus>>(Object.fromEntries(projects.map((project) => [project.id, start(project)])));
  let busy = $state(false);

  const done = $derived(projects.filter((project) => choice[project.id] === "done").length);

  async function save() {
    busy = true;
    // Auch unveränderte: Damit ist entschieden, und die App fragt nicht noch einmal.
    const changes = projects.map((project) => ({ projectId: project.id, status: choice[project.id] ?? project.status }));
    const saved = await app.attempt(async () => {
      await setStatus(changes);
      return true;
    });
    busy = false;
    if (!saved) return;
    await app.refresh();
    onclose();
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.key !== "Escape") return;
    event.stopPropagation();
    later();
  }

  /** Nicht während des Speicherns: Sonst wäre der Dialog zu, obwohl es noch misslingen kann. */
  function later() {
    if (!busy) onclose();
  }
</script>

<svelte:window onkeydowncapture={onkeydown} />

<div class="hintergrund" role="presentation" onclick={(event) => event.target === event.currentTarget && later()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="status-titel">
    <header>
      <h2 id="status-titel">Welche Projekte sind abgeschlossen?</h2>
      <p class="leise">
        Vorschlag: abgeschlossen, wenn es ein fertiges Bild gibt und seit 30 Tagen keine neue Aufnahme dazukam.
        Abgeschlossene Projekte schlägt die App zum Archivieren vor. Neue Aufnahmen öffnen ein Projekt wieder.
      </p>
    </header>

    <ul>
      {#each projects as project (project.id)}
        {@const text = title(project)}
        {@const hint = hints.get(project.id)}
        <li>
          {#if project.mainImage}
            <img src={previewUrl(project.mainImage, 320)} alt="" loading="lazy" />
          {:else}
            <span class="leer"></span>
          {/if}
          <span class="was" title={project.name}>
            <span class="name">{text.name}</span>
            <span class="leise">{hint ? hintText(hint) : ""}</span>
          </span>
          <span class="wahl" role="group" aria-label={text.name}>
            <button
              class:an={choice[project.id] === "open"}
              aria-pressed={choice[project.id] === "open"}
              onclick={() => (choice[project.id] = "open")}>Offen</button
            >
            <button
              class="gold"
              class:an={choice[project.id] === "done"}
              aria-pressed={choice[project.id] === "done"}
              onclick={() => (choice[project.id] = "done")}>Abgeschlossen</button
            >
          </span>
        </li>
      {/each}
    </ul>

    <footer>
      <strong class="zahl">{done} abgeschlossen, {projects.length - done} offen</strong>
      <span class="leise">Jederzeit auf der Projektseite änderbar.</span>
      <button class="knopf" onclick={later} disabled={busy}>Später</button>
      <button class="knopf haupt" onclick={save} disabled={busy}>So übernehmen</button>
    </footer>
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
    width: min(1040px, calc(100vw - 48px));
    max-height: calc(100vh - 60px);
    border: 1px solid var(--linie-hell);
    border-radius: 8px;
    background: var(--flaeche);
    box-shadow: 0 20px 60px rgb(0 0 0 / 55%);
  }

  header {
    padding: 28px 32px 16px;
  }

  h2 {
    margin-bottom: 6px;
    font: 400 30px/1.15 var(--serif);
  }

  .leise {
    color: var(--grau);
    font-size: 12.5px;
  }

  ul {
    flex: 1;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(430px, 1fr));
    gap: 0 36px;
    align-content: start;
    min-height: 0;
    overflow-y: auto;
    padding: 0 32px;
  }

  li {
    display: grid;
    grid-template-columns: 52px minmax(0, 1fr) auto;
    gap: 14px;
    align-items: center;
    padding: 8px 0;
    border-top: 1px solid var(--linie);
  }

  img,
  .leer {
    width: 52px;
    height: 42px;
    border-radius: 3px;
    background: var(--flaeche-hell);
    object-fit: cover;
  }

  .was {
    display: grid;
    min-width: 0;
  }

  .was span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .name {
    font: 400 17px/1.25 var(--serif);
  }

  .wahl button {
    height: 28px;
    padding: 0 9px;
    font-size: 12px;
  }

  footer {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 18px 32px 22px;
    border-top: 1px solid var(--linie-hell);
  }

  footer strong {
    font-weight: 500;
  }

  footer .leise {
    margin-right: auto;
  }
</style>
