<script lang="ts">
  import { app, title } from "../../lib/app.svelte";
  import { bytes, fileCount, integer } from "../../lib/format";
  import { planner } from "../../lib/planner.svelte";
  import { driveOf, offerBytes, rejectedIn } from "../../lib/speicher";
  import { archive, restore, storageData } from "../../lib/speicher.svelte";

  /** IDs der angehakten lights-Ordner. */
  let { chosen = $bindable() }: { chosen: number[] } = $props();

  const projects = $derived(new Map(app.projects.map((project) => [project.id, project])));
  const name = (id: number) => {
    const project = projects.get(id);
    return project ? title(project).name : "";
  };
  const isDone = (id: number) => projects.get(id)?.status === "done";
  const blocked = $derived(planner.busy || app.archiveRunning);

  /** Abgeschlossene zuerst, darin die größten. */
  const offers = $derived(
    (storageData.offers?.archive ?? []).toSorted(
      (a, b) => Number(isDone(b.projectId)) - Number(isDone(a.projectId)) || offerBytes(b) - offerBytes(a),
    ),
  );
  const restores = $derived(storageData.offers?.restore ?? []);
  const picked = $derived(offers.filter((offer) => chosen.includes(offer.lightSetId)));
  const pickedBytes = $derived(picked.reduce((sum, offer) => sum + offerBytes(offer), 0));
  const finished = $derived(offers.filter((offer) => isDone(offer.projectId)));
  const allFinished = $derived(finished.length > 0 && finished.every((offer) => chosen.includes(offer.lightSetId)));
  const drives = $derived([...new Set(picked.map((offer) => driveOf(offer.target)))]);
  const free = $derived(
    (storageData.overview?.volumes ?? []).filter((volume) => drives.includes(volume.letter)).map((volume) => volume.freeBytes),
  );

  function toggle(id: number) {
    chosen = chosen.includes(id) ? chosen.filter((other) => other !== id) : [...chosen, id];
  }
</script>

<section>
  <div class="kopf">
    <div>
      <h2>Archivieren</h2>
      <p class="einleitung">
        Verschiebt Einzelaufnahmen auf die Archivplatte. Jede Datei wird dort zurückgelesen und geprüft, gelöscht wird erst
        danach. Mehrere Projekte laufen nacheinander.
      </p>
    </div>
    {#if finished.length > 1}
      <button
        class="knopf"
        onclick={() => (chosen = allFinished ? [] : finished.map((offer) => offer.lightSetId))}
      >
        {allFinished ? "Auswahl aufheben" : `Alle ${finished.length} abgeschlossenen wählen`}
      </button>
    {/if}
  </div>

  {#if offers.length === 0}
    <p class="leise">Keine Einzelaufnahmen in der Bibliothek.</p>
  {:else}
    <ul>
      {#each offers as offer (offer.lightSetId)}
        {@const extra = rejectedIn([offer])}
        <li class:an={chosen.includes(offer.lightSetId)}>
          <label>
            <input type="checkbox" checked={chosen.includes(offer.lightSetId)} onchange={() => toggle(offer.lightSetId)} />
            <span class="was">
              <span class="name">
                {name(offer.projectId)}
                {#if offer.onlyRejected}<span class="zusatz">nur noch Aussortierte</span>{/if}
                {#if isDone(offer.projectId)}<span class="zusatz gold">abgeschlossen</span>{/if}
              </span>
              <span class="code">{offer.source} → {offer.target}</span>
              {#if offer.existingAtTarget > 0 || (extra && !offer.onlyRejected)}
                <span class="leise zahl">
                  {[
                    offer.existingAtTarget > 0
                      ? `${integer(offer.existingAtTarget)} ${offer.existingAtTarget === 1 ? "liegt" : "liegen"} schon im Archiv`
                      : null,
                    extra && !offer.onlyRejected ? `dazu ${integer(extra.files)} aussortierte (${bytes(extra.bytes)})` : null,
                  ]
                    .filter(Boolean)
                    .join(", ")}
                </span>
              {/if}
            </span>
            <span class="zahl menge">{fileCount(offer.files)}</span>
            <span class="zahl menge">{bytes(offer.bytes)}</span>
          </label>
          <button class="link" onclick={() => app.openProject(offer.projectId)}>Projekt</button>
        </li>
      {/each}
    </ul>
  {/if}
</section>

<section>
  <h2>Zurückholen</h2>
  <p class="einleitung">Holt eine geprüfte Kopie in den Projektordner. Das Archiv bleibt, wie es ist.</p>
  {#if restores.length === 0}
    <p class="leise">Nichts im Archiv, das sich zurückholen ließe.</p>
  {:else}
    <ul>
      {#each restores as offer (offer.lightSetId)}
        <li class="holen">
          <span class="was">
            <button class="name" onclick={() => app.openProject(offer.projectId)}>{name(offer.projectId)}</button>
            <span class="code">{offer.source} → {offer.target}</span>
          </span>
          <span class="zahl menge">{fileCount(offer.files)}</span>
          <span class="zahl menge">{bytes(offer.bytes)}</span>
          <button class="knopf" disabled={blocked} onclick={() => restore(offer)}>Zurückholen …</button>
        </li>
      {/each}
    </ul>
  {/if}
</section>

{#if picked.length > 0}
  <div class="auswahl">
    <p>
      <strong class="zahl">{picked.length === 1 ? name(picked[0]!.projectId) : `${picked.length} Ordner`}, {bytes(pickedBytes)}</strong>
      <span class="leise zahl">
        nach {drives.join(" und ")}{free.length === 1 ? `, dort frei ${bytes(free[0]!)}` : ""}
      </span>
    </p>
    <button class="knopf" onclick={() => (chosen = [])}>Auswahl aufheben</button>
    <button class="knopf voll" disabled={blocked} onclick={() => archive(picked, () => (chosen = []))}>Archivieren …</button>
  </div>
{/if}

<style>
  section {
    margin-bottom: 40px;
  }

  h2 {
    margin-bottom: 8px;
    font: 400 24px/1.2 var(--serif);
  }

  .kopf {
    display: flex;
    align-items: start;
    justify-content: space-between;
    gap: 24px;
  }

  .kopf .knopf {
    flex: none;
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

  li {
    display: flex;
    align-items: center;
    gap: 14px;
    border-top: 1px solid var(--linie);
  }

  li.an {
    background: linear-gradient(to right, rgb(210 174 109 / 8%), transparent 70%);
  }

  label,
  .holen {
    flex: 1;
    display: grid;
    grid-template-columns: 22px minmax(0, 1fr) 104px 92px;
    gap: 14px;
    align-items: center;
    padding: 10px 0;
  }

  label {
    cursor: pointer;
  }

  .holen {
    grid-template-columns: minmax(0, 1fr) 104px 92px 150px;
  }

  .holen .knopf {
    justify-self: end;
  }

  input {
    accent-color: var(--gold);
  }

  .was {
    display: grid;
    gap: 1px;
    justify-items: start;
    min-width: 0;
  }

  button.name:hover,
  .link:hover {
    color: var(--gold);
  }

  .link {
    color: var(--grau);
    font-size: 12.5px;
  }

  .zusatz {
    margin-left: 8px;
    color: var(--grau);
    font-size: 12px;
  }

  .zusatz.gold {
    color: var(--gold);
  }

  .code {
    overflow: hidden;
    max-width: 100%;
    font-size: 11.5px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .menge {
    text-align: right;
  }

  .auswahl {
    position: sticky;
    bottom: 0;
    display: flex;
    align-items: center;
    gap: 14px;
    margin: 0 -28px;
    padding: 16px 28px 20px;
    border-top: 1px solid var(--linie-hell);
    background: var(--nacht);
  }

  .auswahl p {
    flex: 1;
  }

  .auswahl strong {
    margin-right: 10px;
    font: 400 20px/1.2 var(--serif);
  }
</style>
