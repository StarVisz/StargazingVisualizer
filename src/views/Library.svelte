<script lang="ts">
  import PosterDialog from "../components/PosterDialog.svelte";
  import ProjectCard from "../components/ProjectCard.svelte";
  import { seestarDevices } from "../lib/api";
  import { app, title } from "../lib/app.svelte";
  import { filters, hasFinishedImage } from "../lib/filters.svelte";
  import { hours } from "../lib/format";
  import { isPosterImage } from "../lib/poster/auswahl";
  import type { Project } from "../lib/types";

  const KINDS = [
    ["alle", "Alle"],
    ["nebel", "Nebel"],
    ["galaxien", "Galaxien"],
    ["haufen", "Sternhaufen"],
    ["sterne", "Sterne"],
    ["sonnensystem", "Sonnensystem"],
  ] as const;

  const visible = $derived(app.projects.filter((project) => project.kind !== "other"));
  const counts = $derived(Object.fromEntries(KINDS.map(([key]) => [key, visible.filter((p) => filters.ofKind(p, key)).length])));
  const matches = $derived(filters.apply(visible));

  /** Mehrere Ordner desselben Objekts zu einer Karte zusammenfassen. */
  const groups = $derived.by(() => {
    if (!filters.grouped) return matches.map((project) => [project]);
    const byObject = new Map<string, Project[]>();
    for (const project of matches) {
      const key = project.object?.id ?? `projekt-${project.id}`;
      byObject.set(key, [...(byObject.get(key) ?? []), project]);
    }
    // Als Titelbild dient der Ordner mit fertigem Bild und der längsten Belichtung.
    const rank = (project: Project) =>
      (hasFinishedImage(project) ? 2e9 : project.mainImage ? 1e9 : 0) + project.exposure.seconds;
    return [...byObject.values()].map((group) => [...group].sort((a, b) => rank(b) - rank(a)));
  });

  /** Namen, die auf mehreren Karten stehen würden, z. B. drei Ordner zum Höhlennebel. */
  const repeated = $derived.by(() => {
    const names = groups.map((group) => title(group[0]!).name);
    return new Set(names.filter((name, index) => names.indexOf(name) !== index));
  });

  /** „offen“ steht erst auf den Karten, wenn der Nutzer den Stand seiner Projekte einmal festgelegt hat. */
  const decided = $derived(visible.some((project) => project.statusMs !== null));

  /** Ein angeschlossenes Teleskop macht den Knopf auffälliger. Gefragt wird beim Öffnen und beim Zurückkehren. */
  let connected = $state(false);
  const look = () =>
    void seestarDevices()
      .then((devices) => (connected = devices.length > 0))
      .catch(() => (connected = false));
  $effect(look);

  let poster = $state(false);

  let searchField: HTMLInputElement;
  $effect(() => {
    if (!app.searching) return;
    app.searching = false;
    searchField.focus();
    searchField.select();
  });

  const seconds = $derived(visible.reduce((sum, project) => sum + project.exposure.seconds, 0));
</script>

<svelte:window onfocus={look} />

<div class="rahmen">
  <div class="kopf">
    <h1>{visible.length} Projekte{#if seconds > 0}, {hours(seconds)} Stunden Licht{/if}</h1>
    <button
      class="knopf"
      class:haupt={connected}
      data-tour="holen"
      onclick={() => app.openImport()}
      title={connected ? "Ein Teleskop ist angeschlossen" : "Neue Einzelaufnahmen per USB holen"}
    >
      {#if connected}<i class="verbunden"></i>{/if}Vom Teleskop holen
    </button>
    {#if visible.some(isPosterImage)}
      <button class="knopf" data-tour="poster" onclick={() => (poster = true)} title="Alle Objekte eines Jahres auf einem Bild, für Druck und Instagram">
        Jahresposter …
      </button>
    {/if}
    <input class="feld" type="search" placeholder="Name, Katalognummer, Sternbild" bind:value={filters.text} bind:this={searchField} aria-label="Suchen" title="Suchen (/)" />
    <select class="feld" bind:value={filters.show} aria-label="Auswahl">
      <option value="alle">Alle Projekte</option>
      <option value="offen">offene Projekte</option>
      <option value="abgeschlossen">abgeschlossene Projekte</option>
      <option value="dualband">mit Dualband-Aufnahmen</option>
      <option value="breitband">mit Breitband-Aufnahmen</option>
      <option value="archiv">Lights im Archiv</option>
      <option value="lokal">Lights im Projektordner</option>
      <option value="ohnebild">ohne fertiges Bild</option>
    </select>
    <select class="feld" bind:value={filters.sort} aria-label="Sortierung">
      <option value="neu">Neueste zuerst</option>
      <option value="name">Name</option>
      <option value="belichtung">Längste Belichtung</option>
      <option value="groesse">Größter Ordner</option>
    </select>
  </div>

  <div class="arten" role="group" aria-label="Objektart">
    {#each KINDS as [key, label] (key)}
      {#if counts[key]}
        <button class:aktiv={filters.kind === key} aria-pressed={filters.kind === key} onclick={() => (filters.kind = key)}>
          {label} <span class="zahl">{counts[key]}</span>
        </button>
      {/if}
    {/each}
    <label>
      <input type="checkbox" bind:checked={filters.grouped} />
      nach Objekt zusammenfassen
    </label>
  </div>

  <div class="wand">
    {#if groups.length}
      <div class="raster">
        {#each groups as group (group[0]!.id)}
          <ProjectCard
            project={group[0]!}
            others={group.slice(1)}
            ambiguous={repeated.has(title(group[0]!).name)}
            showOpen={decided}
          />
        {/each}
      </div>
    {:else if app.loaded && !app.scanning}
      <div class="leer">
        {#if visible.length}
          <p>Dazu passt kein Projekt.</p>
          <button class="knopf" onclick={() => filters.reset()}>Filter zurücksetzen</button>
        {:else}
          <p>Noch keine Projekte. Gib in den Einstellungen den Ordner an, in dem deine Aufnahmen liegen.</p>
          <button class="knopf" onclick={() => app.open("einstellungen")}>Ordner festlegen</button>
        {/if}
      </div>
    {:else}
      <p class="leer">Deine Ordner werden zum ersten Mal gelesen. Das dauert einige Minuten.</p>
    {/if}
  </div>
</div>

{#if poster}
  <PosterDialog onclose={() => (poster = false)} />
{/if}

<style>
  .rahmen {
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  .kopf {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 24px 28px 12px;
  }

  h1 {
    margin-right: 10px;
    font: 400 26px/1.2 var(--serif);
    white-space: nowrap;
  }

  .verbunden {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: #8fc38f;
  }

  .kopf input[type="search"] {
    flex: 0 1 270px;
    min-width: 120px;
    margin-left: auto;
  }

  label {
    display: flex;
    margin-left: auto;
    align-items: center;
    gap: 8px;
    color: var(--grau);
    font-size: 13px;
  }

  input[type="checkbox"] {
    accent-color: var(--gold);
  }

  .arten {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 22px;
    padding: 0 28px 16px;
  }

  .arten button {
    padding: 4px 0;
    border-bottom: 1px solid transparent;
    color: var(--grau);
  }

  .arten button:hover {
    color: var(--creme);
  }

  .arten button.aktiv {
    border-color: var(--gold);
    color: var(--creme);
  }

  .arten .zahl {
    margin-left: 3px;
    color: var(--grau-dunkel);
    font-size: 12px;
  }

  .wand {
    flex: 1;
    overflow-y: auto;
    padding: 8px 28px 40px;
    scrollbar-gutter: stable;
  }

  .raster {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(258px, 1fr));
    gap: 20px;
  }

  .leer {
    display: grid;
    justify-items: center;
    gap: 18px;
    padding-top: 18vh;
    color: var(--grau);
    text-align: center;
  }
</style>
