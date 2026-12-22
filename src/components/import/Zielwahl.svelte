<script lang="ts">
  import * as api from "../../lib/api";
  import { app, title } from "../../lib/app.svelte";
  import type { ImportGroup, ImportTarget } from "../../lib/types";

  interface Props {
    group: ImportGroup;
    target: ImportTarget;
    disabled: boolean;
    onchange: (target: ImportTarget) => void;
    /** Eine Wahl wird geprüft. Liefert am Ende, ob sie gilt, und schlägt nie fehl. */
    oncheck: (check: Promise<boolean>) => void;
  }

  let { group, target, disabled, onchange, oncheck }: Props = $props();

  let open = $state(false);
  let naming = $state(false);
  let search = $state("");
  let problem = $state<string | null>(null);

  const name = $derived.by(() => {
    if (target.kind !== "project") return target.folder;
    const { projectId, folder } = target;
    const project = app.projects.find((entry) => entry.id === projectId);
    return project ? title(project).name : folder;
  });

  const projects = $derived(
    app.projects
      .filter((project) => project.kind !== "other")
      .map((project) => ({ id: project.id, name: title(project).name, folder: project.name }))
      .filter((entry) => `${entry.name} ${entry.folder}`.toLowerCase().includes(search.trim().toLowerCase()))
      .toSorted((a, b) => a.name.localeCompare(b.name, "de")),
  );

  function toggle() {
    open = !open;
    search = "";
  }

  function choose(action: () => Promise<ImportTarget>) {
    open = false;
    problem = null;
    oncheck(
      app.attempt(action).then((next) => {
        if (next) onchange(next);
        return next !== undefined;
      }),
    );
  }

  function rename(value: string) {
    naming = false;
    problem = null;
    const folder = value.trim();
    if (!folder || (target.kind === "newFolder" && folder === target.folder)) return;
    oncheck(
      api.importTarget({ folder }).then(
        (next) => {
          onchange(next);
          return true;
        },
        (error) => {
          // Am Feld statt unten rechts: Dort sieht man, welcher Name gemeint ist.
          problem = String(error);
          return false;
        },
      ),
    );
  }

  /** Klick daneben schließt die Liste. */
  const outside = (element: HTMLElement) => {
    const close = (event: PointerEvent) => {
      if (!element.contains(event.target as Node)) open = false;
    };
    document.addEventListener("pointerdown", close, true);
    return () => document.removeEventListener("pointerdown", close, true);
  };
</script>

<div class="ziel" {@attach outside}>
  {#if naming && target.kind === "newFolder"}
    <input
      class="feld"
      value={target.folder}
      aria-label={`Ordnername für ${group.name}`}
      {@attach (input: HTMLInputElement) => input.select()}
      onblur={(event) => rename(event.currentTarget.value)}
      onkeydown={(event) => {
        event.stopPropagation();
        if (event.key === "Enter") event.currentTarget.blur();
        if (event.key === "Escape") naming = false;
      }}
    />
  {:else}
    <div class="feld">
      <button class="wert" {disabled} aria-expanded={open} aria-haspopup="listbox" onclick={toggle}>
        {#if target.kind === "newFolder"}<span class="neu">neuer Ordner</span>{/if}
        <span class="name">{name}</span>
        {#if target.kind === "project"}<span class="code">{target.lightsDir}</span>{/if}
      </button>
      {#if target.kind === "newFolder"}
        <button class="klein" {disabled} aria-label="Ordner umbenennen" title="Ordner umbenennen" onclick={() => (naming = true)}>✎</button>
      {/if}
      <button class="klein" {disabled} aria-label="Anderes Ziel wählen" title="Anderes Ziel wählen" onclick={toggle}>▾</button>
    </div>
  {/if}

  {#if open}
    <div class="liste">
      <input
        class="feld"
        type="search"
        placeholder="Projekt suchen"
        bind:value={search}
        {@attach (input: HTMLInputElement) => input.focus()}
        onkeydown={(event) => {
          if (event.key !== "Escape") return;
          event.stopPropagation();
          open = false;
        }}
      />
      <div class="eintraege" role="listbox" aria-label="Ziel">
        {#if !search && target.kind === "project"}
          <button role="option" aria-selected="false" onclick={() => choose(() => api.importNewFolder(group.key))}>
            <span class="neu">neuer Ordner</span> eigenes Projekt anlegen
          </button>
        {/if}
        {#each projects as project (project.id)}
          <button
            role="option"
            aria-selected={target.kind === "project" && target.projectId === project.id}
            onclick={() => choose(() => api.importTarget({ projectId: project.id }))}
          >
            {project.name} <span class="code">{project.folder}</span>
          </button>
        {:else}
          <p>Kein Projekt heißt so.</p>
        {/each}
      </div>
    </div>
  {/if}
  {#if problem}<p class="problem">{problem}</p>{/if}
</div>

<style>
  .ziel {
    position: relative;
  }

  .ziel > .feld {
    display: flex;
    align-items: center;
    width: 100%;
    padding: 0 6px 0 0;
  }

  input.feld {
    width: 100%;
    padding: 0 12px !important;
  }

  .wert {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    height: 100%;
    padding-left: 12px;
    text-align: left;
  }

  .wert .code {
    overflow: hidden;
    font-size: 12px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .wert .name {
    flex: 0 1 auto;
  }

  .wert .code {
    flex: 1 20 0;
  }

  .neu {
    padding: 1px 8px;
    border-radius: 3px;
    background: rgb(210 174 109 / 18%);
    color: var(--gold);
    font-size: 12px;
    white-space: nowrap;
  }

  .klein {
    width: 26px;
    height: 100%;
    color: var(--grau);
  }

  .klein:hover:not(:disabled) {
    color: var(--gold);
  }

  .liste {
    position: absolute;
    inset: calc(100% + 4px) 0 auto;
    z-index: 5;
    padding: 8px;
    border: 1px solid var(--linie-hell);
    border-radius: 6px;
    background: var(--flaeche-hell);
    box-shadow: 0 16px 44px rgb(0 0 0 / 55%);
  }

  .eintraege {
    display: grid;
    max-height: 264px;
    margin-top: 6px;
    overflow-y: auto;
  }

  .eintraege button {
    padding: 7px 8px;
    border-radius: 4px;
    text-align: left;
  }

  .eintraege button:hover,
  .eintraege button[aria-selected="true"] {
    background: rgb(210 174 109 / 12%);
  }

  .eintraege .code {
    margin-left: 6px;
    font-size: 11.5px;
  }

  .eintraege p {
    padding: 8px;
    color: var(--grau);
  }

  .problem {
    margin-top: 4px;
    color: var(--rot);
    font-size: 12.5px;
  }
</style>
