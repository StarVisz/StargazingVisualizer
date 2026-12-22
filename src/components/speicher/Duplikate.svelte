<script lang="ts">
  import * as api from "../../lib/api";
  import { app, title, type StorageTab } from "../../lib/app.svelte";
  import { bytes, integer } from "../../lib/format";
  import type { DuplicateLights, IdenticalReport } from "../../lib/types";

  let { ontab }: { ontab: (tab: StorageTab) => void } = $props();

  let duplicates = $state.raw<DuplicateLights[] | null>(null);
  let identical = $state.raw<IdenticalReport | null>(null);
  let comparing = $state(false);

  const names = $derived(new Map(app.projects.map((project) => [project.id, title(project).name])));

  $effect(() => {
    void app.revision;
    void app.archiveRevision;
    void app.attempt(api.duplicateLights).then((result) => (duplicates = result ?? duplicates));
  });

  async function compareImages() {
    comparing = true;
    identical = (await app.attempt(api.identicalImages)) ?? identical;
    comparing = false;
  }

  /** Wie sich eine Gruppe doppelter Einzelaufnahmen auflösen lässt, und welcher Reiter das kann. */
  function advice(group: DuplicateLights): { text: string; tab: StorageTab | null } {
    const library = group.folders.filter((folder) => folder.role === "library").length;
    if (library === 0) {
      return {
        text: "Alle Kopien liegen im Archiv. Unter „Aufräumen“ bietet die App die überzählige an und vergleicht vorher den Inhalt.",
        tab: "aufraeumen",
      };
    }
    if (library === 1) {
      return {
        text: "Die Kopie in der Bibliothek lässt sich über „Archivieren“ entfernen: Die App erkennt die gleichen Dateien im Archiv, vergleicht sie und löscht die Quelle erst danach.",
        tab: "archiv",
      };
    }
    return { text: "Mehrere Projektordner in der Bibliothek. Hier löscht die App nichts von selbst.", tab: null };
  }

  const files = (count: number) => (count === 1 ? "1 Datei" : `${integer(count)} Dateien`);
</script>

<section>
  <h2>Doppelte Einzelaufnahmen</h2>
  <p class="einleitung">
    Einzelaufnahmen erkennt die App an Name und Größe, denn die Teleskope schreiben die Aufnahmezeit in den Dateinamen.
    Gelöscht wird hier nichts, die Hinweise führen zu den Reitern, die vorher den Inhalt vergleichen.
  </p>
  {#if duplicates && duplicates.length === 0}
    <p class="leise">Keine Einzelaufnahme liegt doppelt.</p>
  {/if}
  <ul>
    {#each duplicates ?? [] as group (group.folders.map((folder) => folder.lightSetId).join("-"))}
      {@const hint = advice(group)}
      <li>
        <p>
          <strong class="zahl">{files(group.files)}, {bytes(group.bytes)}</strong>
          <span class="leise zahl">liegen {group.folders.length}-mal, zusätzlich belegt: {bytes(group.extraBytes)}</span>
        </p>
        {#each group.folders as folder (folder.lightSetId)}
          <div class="ordner" class:weg={!folder.available}>
            <span class="etikett">{folder.role === "library" ? "Bibliothek" : "Archiv"}</span>
            <span class="code">{folder.path}</span>
            <span class="leise zahl">
              {folder.files > group.files ? `${integer(folder.files)} Dateien insgesamt` : ""}
              {folder.available ? "" : "Laufwerk fehlt"}
            </span>
            <button class="link" onclick={() => app.openProject(folder.projectId)}>{names.get(folder.projectId) ?? ""}</button>
          </div>
        {/each}
        <p class="hinweis">
          {hint.text}
          {#if hint.tab}<button class="link" onclick={() => ontab(hint.tab!)}>Zum Reiter</button>{/if}
        </p>
      </li>
    {/each}
  </ul>

  <h3>Bilder mit gleichem Inhalt</h3>
  <p class="einleitung">
    Bei Bildern täuscht der Name: Alle Seestar-Stacks sind gleich groß, und Siril nennt Zwischenstände in jedem Projekt
    gleich. Deshalb vergleicht die App den Inhalt aller gleich großen Bilder: erst an vier Stellen, und wo die
    übereinstimmen, jedes Byte (BLAKE3). Auf der Festplatte kann das etwas dauern. Es wird nur gelesen.
  </p>
  <button class="knopf" disabled={comparing} onclick={compareImages}>
    {comparing ? "Vergleicht …" : identical ? "Neu vergleichen" : "Inhalte vergleichen"}
  </button>
  {#if identical}
    <p class="leise abstand zahl">
      {integer(identical.compared)} Bilder verglichen ({bytes(identical.bytesRead)} gelesen).
      {identical.groups.length ? "" : "Kein Bild liegt mit gleichem Inhalt doppelt."}
    </p>
    <ul>
      {#each identical.groups as group (group.files.map((file) => file.imageId).join("-"))}
        <li>
          <p><strong class="zahl">{group.files.length}-mal {bytes(group.sizeBytes)}</strong></p>
          {#each group.files as file (file.imageId)}
            <div class="ordner">
              <span class="code">{file.path}</span>
              <button class="link" onclick={() => app.attempt(() => api.revealImage(file.imageId))}>Im Explorer zeigen</button>
            </div>
          {/each}
        </li>
      {/each}
    </ul>
    {#each identical.unreadable as problem (problem)}<p class="leise">Nicht lesbar: {problem}</p>{/each}
  {/if}
</section>

<style>
  section {
    padding-bottom: 60px;
  }

  h2 {
    margin-bottom: 8px;
    font: 400 24px/1.2 var(--serif);
  }

  h3 {
    margin: 26px 0 10px;
    color: var(--grau);
    font: 400 17px/1.2 var(--serif);
  }

  .einleitung {
    max-width: 760px;
    margin-bottom: 18px;
    color: var(--grau);
  }

  .leise {
    color: var(--grau);
    font-size: 12.5px;
  }

  .abstand {
    margin-top: 14px;
  }

  li {
    padding: 14px 0;
    border-top: 1px solid var(--linie);
  }

  .ordner {
    display: grid;
    grid-template-columns: 90px minmax(0, 1fr) auto auto;
    align-items: baseline;
    gap: 14px;
    padding: 4px 0;
    font-size: 13px;
  }

  .ordner .code {
    overflow: hidden;
    font-size: 12px;
    text-overflow: ellipsis;
    white-space: nowrap;
    user-select: text;
  }

  .weg {
    color: var(--grau-dunkel);
  }

  .hinweis {
    margin-top: 8px;
    color: var(--grau);
    font-size: 13px;
  }

  .link {
    color: var(--gold);
    text-decoration: underline;
    text-underline-offset: 2px;
    white-space: nowrap;
  }
</style>
