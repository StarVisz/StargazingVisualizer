<script lang="ts">
  import { previewUrl } from "../../lib/api";
  import { app, title } from "../../lib/app.svelte";
  import { bytes, frameCount, integer } from "../../lib/format";
  import { planner } from "../../lib/planner.svelte";
  import { driveOf, partsOf, type Part } from "../../lib/speicher";
  import { archive, restore, storageData } from "../../lib/speicher.svelte";
  import type { Tile } from "../../lib/treemap";
  import type { LocationRow, Project, StorageOverview } from "../../lib/types";
  import Flaeche from "./Flaeche.svelte";

  let { entry, project }: { entry: StorageOverview["projects"][number]; project: Project | null } = $props();

  const text = $derived(project ? title(project) : { name: entry.name, kind: "" });
  const blocked = $derived(planner.busy || app.archiveRunning);

  const inside = (path: string, location: LocationRow) => {
    const [file, folder] = [path.toLowerCase(), location.path.toLowerCase()];
    return file === folder || file.startsWith(`${folder}\\`);
  };
  const archivable = (location: LocationRow) =>
    (storageData.offers?.archive ?? []).filter((offer) => offer.projectId === entry.id && inside(offer.source, location));
  const restorable = (location: LocationRow) =>
    (storageData.offers?.restore ?? []).filter((offer) => offer.projectId === entry.id && inside(offer.source, location));
</script>

<div class="zoom">
  <button class="foto" onclick={() => app.openProject(entry.id)} title="Projekt öffnen">
    {#if project?.mainImage}<img src={previewUrl(project.mainImage, 1600)} alt="" />{/if}
    <span class="schatten"></span>
    <span class="text">
      <span class="etikett">{text.kind}</span>
      <span class="name">{text.name}</span>
      <span class="leise zahl">
        {bytes(entry.sizeBytes)} insgesamt{project?.status === "done" ? ", abgeschlossen" : ""}
      </span>
    </span>
  </button>

  <div class="orte">
    {#each entry.locations as location (location.id)}
      <div class="ort" style:flex-grow={Math.max(location.sizeBytes, entry.sizeBytes * 0.25)} class:weg={!location.available}>
        <p class="kopf">
          <b>{driveOf(location.path)}</b>
          <span class="code">{location.path}</span>
          <span class="leise zahl">{location.available ? bytes(location.sizeBytes) : "Laufwerk fehlt"}</span>
        </p>
        <div class="teile">
          <Flaeche items={partsOf(location)} value={(part) => part.bytes} key={(part) => part.label}>
            {#snippet tile(part: Tile<Part>)}
              <div
                class="teil"
                style:background={`color-mix(in srgb, ${part.item.color} 26%, var(--flaeche))`}
                style:box-shadow={`inset 3px 0 ${part.item.color}`}
                title={`${part.item.label}: ${bytes(part.item.bytes)}`}
              >
                {#if part.width > 130 && part.height > 56}
                  <p class="was">{part.item.label}</p>
                  <p class="leise zahl">{bytes(part.item.bytes)}</p>
                  {#if part.item.lights && part.height > 134 && part.width > 180}
                    {#each archivable(location) as offer (offer.lightSetId)}
                      <button class="knopf haupt" disabled={blocked} onclick={() => archive([offer])}>Archivieren …</button>
                      <p class="leise zahl">
                        {frameCount(offer.files)}{#if offer.existingAtTarget > 0}, {integer(offer.existingAtTarget)} davon
                          {offer.existingAtTarget === 1 ? "liegt" : "liegen"} schon auf {driveOf(offer.target)}{/if}
                      </p>
                    {/each}
                    {#each restorable(location) as offer (offer.lightSetId)}
                      <button class="knopf" disabled={blocked} onclick={() => restore(offer)}>Zurückholen …</button>
                      <p class="leise zahl">{frameCount(offer.files)} nach {driveOf(offer.target)}</p>
                    {/each}
                  {/if}
                {/if}
              </div>
            {/snippet}
          </Flaeche>
        </div>
      </div>
    {/each}
  </div>
</div>

<style>
  .zoom {
    display: grid;
    grid-template-columns: minmax(240px, 372px) minmax(0, 1fr);
    gap: 24px;
    height: 100%;
  }

  .foto {
    position: relative;
    overflow: hidden;
    border-radius: 3px;
    background: var(--flaeche);
    text-align: left;
  }

  .foto img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .schatten {
    position: absolute;
    inset: 0;
    background: linear-gradient(to top, rgb(8 10 17 / 90%), transparent 60%);
  }

  .text {
    position: absolute;
    inset: auto 18px 18px;
    display: grid;
    gap: 2px;
  }

  .name {
    font: 400 32px/1.1 var(--serif);
  }

  .foto:hover .name {
    color: var(--gold);
  }

  .orte {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: 0;
  }

  .ort {
    display: flex;
    flex: 1 1 0;
    flex-direction: column;
    gap: 8px;
    min-height: 96px;
  }

  .weg {
    opacity: 0.5;
  }

  .kopf {
    display: flex;
    align-items: baseline;
    gap: 12px;
  }

  .kopf b {
    font-weight: 600;
  }

  .kopf .code {
    flex: 1;
    overflow: hidden;
    font-size: 12px;
    text-overflow: ellipsis;
    user-select: text;
    white-space: nowrap;
  }

  .teile {
    flex: 1;
    min-height: 0;
  }

  .teil {
    display: flex;
    flex-direction: column;
    align-items: start;
    gap: 2px;
    width: 100%;
    height: 100%;
    padding: 12px 14px;
  }

  .was {
    font-weight: 500;
  }

  .teil .knopf {
    margin: 10px 0 4px;
  }

  .leise {
    color: var(--grau);
    font-size: 12.5px;
  }
</style>
