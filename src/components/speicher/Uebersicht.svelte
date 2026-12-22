<script lang="ts">
  import * as api from "../../lib/api";
  import { app, title } from "../../lib/app.svelte";
  import { bytes, integer } from "../../lib/format";
  import { planner } from "../../lib/planner.svelte";
  import { bytesOn, cleanupDrive, cleanupTitle, driveOf, driveRole, offerBytes } from "../../lib/speicher";
  import { archive, storageData } from "../../lib/speicher.svelte";
  import { agoText, newSuggestions, statusHints } from "../../lib/status";
  import { labelSize, type Tile } from "../../lib/treemap";
  import type { Project, StorageOverview } from "../../lib/types";
  import Flaeche from "./Flaeche.svelte";
  import ProjektOrdner from "./ProjektOrdner.svelte";

  interface Props {
    storage: StorageOverview;
    /** Fragt, welche Projekte abgeschlossen sind. */
    onstatus: () => void;
    /** Öffnet den Reiter „Archivieren“ mit diesen Ordnern vorausgewählt. */
    onselect: (lightSetIds: number[]) => void;
  }

  let { storage, onstatus, onselect }: Props = $props();

  type Entry = StorageOverview["projects"][number];

  /** Gewähltes Laufwerk, `null`: alle, `undefined`: noch nichts gewählt */
  let picked = $state<string | null | undefined>(undefined);
  let zoomed = $state<number | null>(null);

  const projects = $derived(new Map(app.projects.map((project) => [project.id, project])));
  const hints = $derived(statusHints(app.projects, new Date()));
  const suggested = $derived(newSuggestions(app.projects, hints).length);

  /** Bibliothek zuerst, dort wird der Platz knapp. */
  const volumes = $derived(
    storage.volumes.toSorted((a, b) => {
      const rank = (letter: string) => (driveRole(letter, storageData.roots).startsWith("Bibliothek") ? 0 : 1);
      return rank(a.letter) - rank(b.letter) || a.letter.localeCompare(b.letter);
    }),
  );
  const home = $derived(volumes[0]?.letter ?? "");
  const drive = $derived(picked === undefined ? home : picked);

  const done = $derived(
    (storageData.offers?.archive ?? [])
      .filter((offer) => projects.get(offer.projectId)?.status === "done")
      .toSorted((a, b) => offerBytes(b) - offerBytes(a)),
  );
  const rest = $derived(done.slice(1));
  const restBytes = $derived(rest.reduce((sum, offer) => sum + offerBytes(offer), 0));
  const targets = $derived([...new Set(rest.map((offer) => driveOf(offer.target)))].join(" und "));
  const cleanup = $derived((storageData.cleanup ?? []).filter((offer) => cleanupDrive(offer) === home));
  const cleanupBytes = $derived(cleanup.reduce((sum, offer) => sum + offer.bytes, 0));
  const freeable = $derived(
    done.filter((offer) => driveOf(offer.source) === home).reduce((sum, offer) => sum + offerBytes(offer), 0) + cleanupBytes,
  );
  /** Wohin die abgeschlossenen Projekte auf der Karte könnten. */
  const arrows = $derived(
    new Map(
      done
        .filter((offer) => drive === null || driveOf(offer.source) === drive)
        .map((offer) => [offer.projectId, driveOf(offer.target)]),
    ),
  );

  const shown = $derived(storage.projects.filter((project) => bytesOn(project, drive) > 0));
  const zoomedEntry = $derived(storage.projects.find((project) => project.id === zoomed) ?? null);
  const blocked = $derived(planner.busy || app.archiveRunning);

  const size = (project: Entry) => bytesOn(project, drive);
  const name = (id: number) => {
    const project = projects.get(id);
    return project ? title(project).name : "";
  };
  const since = (id: number) => {
    const days = hints.get(id)?.days;
    return days == null ? "" : `, letzte Aufnahme ${agoText(days)}`;
  };
  const picture = (project: Project | undefined, tile: Tile<Entry>) =>
    project?.mainImage ? api.previewUrl(project.mainImage, Math.max(tile.width, tile.height) > 340 ? 720 : 320) : null;

  function onkeydown(event: KeyboardEvent) {
    if (event.key === "Escape" && zoomed !== null && !planner.plan) zoomed = null;
  }
</script>

<svelte:window {onkeydown} />

<div class="uebersicht">
  <section class="laufwerke">
    {#each volumes as volume (volume.letter)}
      {@const free = volume.letter === home ? Math.min(freeable, volume.astroBytes) : 0}
      {@const other = Math.max(0, volume.totalBytes - volume.freeBytes - volume.astroBytes)}
      <div class="laufwerk">
        <p class="kopf">
          <b>{volume.letter}</b>
          <span class="leise">
            {[volume.isHdd === true ? "Festplatte" : volume.isHdd === false ? "SSD" : volume.label, driveRole(volume.letter, storageData.roots)]
              .filter(Boolean)
              .join(", ")}
          </span>
          <span class="zahl frei"><strong>{bytes(volume.freeBytes)}</strong> frei von {bytes(volume.totalBytes)}</span>
        </p>
        <div class="balken" role="img" aria-label={`Astrofotos ${bytes(volume.astroBytes)}, frei ${bytes(volume.freeBytes)}`}>
          <i class="astro" style:flex={volume.astroBytes - free} title={`Astrofotos: ${bytes(volume.astroBytes)}`}></i>
          {#if free > 0}<i class="schraffur" style:flex={free} title={`Davon freiräumbar: ${bytes(free)}`}></i>{/if}
          <i class="anderes" style:flex={other} title={`Anderes: ${bytes(other)}`}></i>
          <i style:flex={volume.freeBytes}></i>
        </div>
      </div>
    {/each}
    {#if freeable > 0}
      <div class="freiraeumbar">
        <p class="etikett">Auf {home} sofort freiräumbar</p>
        <p class="gross zahl">{bytes(freeable)}</p>
      </div>
    {/if}
  </section>

  {#if suggested > 0 || done.length > 0 || cleanup.length > 0}
    <section class="schritte">
      {#if suggested > 0}
        <div class="schritt">
          <div>
            <h3>{suggested === 1 ? "1 Projekt sieht" : `${integer(suggested)} Projekte sehen`} abgeschlossen aus</h3>
            <p class="leise">Abgeschlossene schlägt die App zum Archivieren vor</p>
          </div>
          <button class="knopf haupt" onclick={onstatus}>Ansehen …</button>
        </div>
      {/if}
      {#if done[0]}
        {@const offer = done[0]}
        <div class="schritt">
          <div>
            <h3>{name(offer.projectId)} archivieren</h3>
            <p class="leise zahl">{bytes(offerBytes(offer))}{since(offer.projectId)}</p>
          </div>
          <button class="knopf" class:haupt={suggested === 0} disabled={blocked} onclick={() => archive([offer])}>
            Archivieren …
          </button>
        </div>
      {/if}
      {#if rest.length > 0}
        <div class="schritt">
          <div>
            <h3>{rest.length === 1 ? "1 weiteres abgeschlossenes Projekt" : `${integer(rest.length)} weitere abgeschlossene Projekte`}</h3>
            <p class="leise zahl">zusammen {bytes(restBytes)} nach {targets}</p>
          </div>
          <button class="knopf" onclick={() => onselect(done.map((offer) => offer.lightSetId))}>Ansehen</button>
        </div>
      {/if}
      {#if cleanup.length > 0}
        <div class="schritt">
          <div>
            <h3>{cleanupTitle(cleanup)}</h3>
            <p class="leise zahl">{bytes(cleanupBytes)} in den Papierkorb</p>
          </div>
          <button
            class="knopf"
            disabled={blocked}
            onclick={() => planner.open(() => api.planCleanup(cleanup.map((offer) => offer.key)))}
          >
            Aufräumen …
          </button>
        </div>
      {/if}
    </section>
  {/if}

  <div class="zeile">
    <div class="wahl" role="group" aria-label="Laufwerk">
      {#each volumes as volume (volume.letter)}
        <button class:an={drive === volume.letter} aria-pressed={drive === volume.letter} onclick={() => (picked = volume.letter)}>
          {volume.letter}
        </button>
      {/each}
      {#if volumes.length > 1}
        <button class:an={drive === null} aria-pressed={drive === null} onclick={() => (picked = null)}>
          {volumes.length === 2 ? "Beide" : "Alle"}
        </button>
      {/if}
    </div>
    {#if zoomedEntry}
      <button class="zurueck" onclick={() => (zoomed = null)}>← Alle Projekte</button>
    {:else}
      <span class="leise">
        Fläche = Platz auf {drive ?? (volumes.length === 2 ? "beiden Laufwerken" : "allen Laufwerken")}. Klick auf ein
        Projekt zeigt seine Ordner.
      </span>
    {/if}
  </div>

  <section class="karte" aria-label="Platz je Projekt">
    {#if zoomedEntry}
      <ProjektOrdner entry={zoomedEntry} project={projects.get(zoomedEntry.id) ?? null} />
    {:else}
      <Flaeche items={shown} value={size} key={(project) => project.id}>
        {#snippet tile(entry: Tile<Entry>)}
          {@const project = projects.get(entry.item.id)}
          {@const label = project ? title(project).name : entry.item.name}
          {@const font = labelSize(label, entry.width, entry.height)}
          {@const source = picture(project, entry)}
          {@const arrow = arrows.get(entry.item.id)}
          <button class="foto" title={`${label}: ${bytes(size(entry.item))}`} onclick={() => (zoomed = entry.item.id)}>
            {#if source}<img src={source} alt="" loading="lazy" decoding="async" />{/if}
            <span class="schatten"></span>
            {#if arrow && font !== null && entry.height > 92}
              <span class="pfeil">{entry.width < 170 || entry.height < 110 ? "" : "abgeschlossen "}→ {arrow}</span>
            {/if}
            {#if font !== null}
              <span class="text">
                <span class="titel" style:font-size={`${font}px`}>{label}</span>
                <span class="zahl menge">{bytes(size(entry.item))}</span>
              </span>
            {/if}
          </button>
        {/snippet}
      </Flaeche>
    {/if}
  </section>
</div>

<style>
  .uebersicht {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 20px;
    min-height: 600px;
    padding-bottom: 24px;
  }

  .laufwerke {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: 20px 48px;
  }

  .laufwerk {
    flex: 1 1 340px;
  }

  .kopf {
    display: flex;
    align-items: baseline;
    gap: 12px;
    margin-bottom: 8px;
  }

  .kopf b {
    font: 400 22px/1 var(--serif);
  }

  .kopf strong {
    color: var(--creme);
    font-size: 15px;
    font-weight: 500;
  }

  .frei {
    margin-left: auto;
    color: var(--grau);
    font-size: 12.5px;
    white-space: nowrap;
  }

  .leise {
    color: var(--grau);
    font-size: 12.5px;
  }

  .balken {
    display: flex;
    gap: 2px;
    height: 12px;
    overflow: hidden;
    border-radius: 3px;
    background: var(--flaeche-hell);
  }

  .balken i {
    display: block;
  }

  .astro {
    background: var(--gold);
  }

  .anderes {
    background: var(--linie-hell);
  }

  .schraffur {
    background: repeating-linear-gradient(-45deg, var(--gold) 0 4px, #4f432c 4px 8px);
  }

  .freiraeumbar {
    flex: 0 1 330px;
  }

  .gross {
    font: 400 44px/1.05 var(--serif);
  }

  .schritte {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(330px, 1fr));
    gap: 14px;
  }

  .schritt {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 14px 16px;
    border: 1px solid var(--linie-hell);
    border-radius: 6px;
    background: var(--flaeche);
  }

  .schritt .knopf {
    flex: none;
  }

  h3 {
    margin-bottom: 4px;
    font: 400 18px/1.2 var(--serif);
    text-wrap: balance;
  }

  .zeile {
    display: flex;
    align-items: center;
    gap: 20px;
  }

  .zurueck {
    color: var(--gold);
  }

  .karte {
    flex: 1;
    min-height: 340px;
  }

  .foto {
    position: relative;
    display: block;
    width: 100%;
    height: 100%;
    background: var(--flaeche);
    text-align: left;
  }

  .foto:focus-visible {
    outline-offset: -3px;
  }

  .foto img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    transition: transform 0.5s cubic-bezier(0.2, 0.7, 0.2, 1);
  }

  .foto:hover img {
    transform: scale(1.03);
  }

  .schatten {
    position: absolute;
    /* Ein Punkt Überstand: Bei krummen Kachelgrößen blitzte sonst unten eine Bildzeile durch. */
    inset: 0 0 -1px;
    background: linear-gradient(to top, rgb(8 10 17 / 88%), rgb(8 10 17 / 30%) 45%, transparent 70%);
    transition: box-shadow 0.2s;
  }

  .foto:hover .schatten {
    box-shadow: inset 0 0 0 1px var(--gold-matt);
  }

  .pfeil {
    position: absolute;
    top: 9px;
    left: 9px;
    padding: 2px 8px;
    border-radius: 3px;
    background: rgb(8 10 17 / 82%);
    color: var(--gold);
    font-size: 11.5px;
    font-weight: 500;
  }

  .text {
    position: absolute;
    inset: auto 10px 9px;
    display: grid;
  }

  .titel {
    font-family: var(--serif);
    line-height: 1.16;
  }

  .menge {
    font-size: 12px;
    line-height: 17px;
  }
</style>
