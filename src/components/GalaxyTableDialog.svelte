<script lang="ts">
  import { untrack } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { cancelGalaxyDownload, downloadGalaxies, galaxyStatus, imageGalaxies } from "../lib/api";
  import { dialogKey } from "../lib/dialog";
  import { app } from "../lib/app.svelte";
  import { exportUrl, fileStem, loadImage, saveCanvas, stamp } from "../lib/export";
  import { integer } from "../lib/format";
  import {
    type Tile,
    byBrightness,
    drawOverview,
    drawPoster,
    drawSheet,
    isGalaxy,
    posterLayout,
    sheetSize,
    tileSide,
  } from "../lib/galaxien";
  import { creditLines, fullText, type Use } from "../lib/quellen";
  import { resized, scaleArcsec, skyToImage } from "../lib/sky/wcs";
  import { drawGrid } from "../lib/tafeln/annotationen";
  import { GREY, loadPanelFonts, SANS } from "../lib/tafeln/stil";
  import { credit } from "../lib/teilen/autor.svelte";
  import type { Galaxy, GalaxyStatus, ImageRow } from "../lib/types";

  interface Props {
    image: ImageRow;
    name: string;
    /** Kennung des Objekts für den Kopf der Gesamtübersicht, z. B. `M 31` */
    code: string;
    folder: string | null;
    onclose: () => void;
  }

  let { image, name, code, folder, onclose }: Props = $props();

  const USES: Use[] = ["nedlvs"];

  let status = $state.raw<GalaxyStatus | null>(null);
  let progress = $state.raw<{ done: number; total: number } | null>(null);
  let galaxies = $state.raw<Galaxy[] | null>(null);
  let picture = $state.raw<HTMLImageElement | null>(null);
  let loadError = $state<string | null>(null);
  let onlyWithZ = $state(true);
  let onlyGalaxies = $state(true);
  let limit = $state(120);
  let view = $state<"gesamt" | "tafel" | "uebersicht">("gesamt");
  let grid = $state(true);
  let sheet: HTMLCanvasElement;
  let overview: HTMLCanvasElement;
  let poster: HTMLCanvasElement;
  const author = $derived(credit.name.trim());

  const ready = $derived(Boolean(status?.ready));
  const imageKey = $derived(`${image.id}:${image.modifiedMs}:${image.wcsSource ?? ""}:${Boolean(image.wcs)}`);

  let active = true;
  let refreshRun = 0;
  let loadRun = 0;

  $effect(() => {
    active = true;
    const stops = [
      listen<{ done: number; total: number }>("galaxien-fortschritt", ({ payload }) => {
        if (active) progress = payload;
      }),
      listen("galaxien-fertig", () => {
        if (!active) return;
        progress = null;
        void refresh();
      }),
      listen<string>("galaxien-fehler", ({ payload }) => {
        if (!active) return;
        progress = null;
        app.say(payload);
        void refresh();
      }),
    ];
    void refresh();
    return () => {
      active = false;
      refreshRun++;
      stops.forEach((stop) => void stop.then((unlisten) => unlisten()));
    };
  });

  $effect(() => {
    if (!ready) return;
    void imageKey;
    const currentImage = untrack(() => image);
    const mine = ++loadRun;
    galaxies = null;
    picture = null;
    loadError = null;
    void (async () => {
      try {
        const [found, , loaded] = await Promise.all([
          imageGalaxies(currentImage.id),
          loadPanelFonts(),
          loadImage(exportUrl(currentImage, 0)),
        ]);
        if (mine !== loadRun) return;
        galaxies = found;
        picture = loaded;
      } catch (error) {
        if (mine !== loadRun) return;
        const message = error instanceof Error && error.message ? error.message : String(error);
        loadError = message || "Galaxien-Tafel ließ sich nicht laden.";
        app.say(loadError);
      }
    })();
    return () => {
      if (mine === loadRun) loadRun++;
    };
  });

  async function refresh() {
    const mine = ++refreshRun;
    try {
      const next = await galaxyStatus();
      if (!active || mine !== refreshRun) return;
      if (!next.ready) loadError = null;
      status = next;
    } catch (error) {
      if (!active || mine !== refreshRun) return;
      const message = error instanceof Error && error.message ? error.message : String(error);
      loadError = message || "Katalogstatus ließ sich nicht prüfen.";
      app.say(loadError);
    }
  }

  async function start() {
    progress = { done: 0, total: 0 };
    await app.attempt(downloadGalaxies);
    if (active) await refresh();
  }

  const tiles = $derived.by((): Tile[] => {
    if (!galaxies || !picture || !image.wcs) return [];
    const width = picture.naturalWidth;
    const height = picture.naturalHeight;
    const wcs = resized(image.wcs, width, height);
    const arcsec = scaleArcsec(wcs);
    return galaxies
      .filter((galaxy) => (!onlyGalaxies || isGalaxy(galaxy)) && (!onlyWithZ || galaxy.z !== null))
      .toSorted(byBrightness)
      .slice(0, limit)
      .flatMap((galaxy) => {
        const point = skyToImage(wcs, galaxy.ra, galaxy.dec);
        if (!point || point[0] < 0 || point[1] < 0 || point[0] > width || point[1] > height) return [];
        return [{ galaxy, x: point[0], y: point[1], side: tileSide(galaxy, arcsec, width, height) }];
      });
  });

  /** Höhe des Streifens für die Quellenzeile unter Tafel und Übersicht. Die Gesamtübersicht nennt sie in ihrem Fuß. */
  const stripHeight = (width: number) => Math.round(width * 0.02);

  function drawStrip(context: CanvasRenderingContext2D, width: number, top: number) {
    const height = stripHeight(width);
    context.save();
    context.fillStyle = "#000";
    context.fillRect(0, top, width, height);
    const font = (size: number) => `400 ${size}px ${SANS}`;
    const { size, lines } = creditLines(USES, width - 2 * height, Math.round(height * 0.42), (text, own) => {
      context.font = font(own);
      return context.measureText(text).width;
    });
    context.font = font(size);
    context.fillStyle = GREY;
    context.textAlign = "right";
    context.textBaseline = "middle";
    context.fillText(lines.join(" "), width - height / 2, top + height / 2);
    context.restore();
  }

  $effect(() => {
    if (!picture || !tiles.length || !sheet || !overview) return;
    const [width, height] = sheetSize(tiles.length);
    sheet.width = width;
    sheet.height = height + stripHeight(width);
    const sheetContext = sheet.getContext("2d");
    if (sheetContext) {
      drawSheet(sheetContext, picture, tiles);
      drawStrip(sheetContext, width, height);
    }
    const scale = Math.min(1, 3000 / Math.max(picture.naturalWidth, picture.naturalHeight));
    overview.width = Math.round(picture.naturalWidth * scale);
    const photoHeight = Math.round(picture.naturalHeight * scale);
    overview.height = photoHeight + stripHeight(overview.width);
    const overviewContext = overview.getContext("2d");
    if (overviewContext) {
      drawOverview(overviewContext, picture, overview.width, photoHeight, tiles, scale);
      drawStrip(overviewContext, overview.width, photoHeight);
    }
  });

  $effect(() => {
    if (!picture || !tiles.length || !poster) return;
    const width = picture.naturalWidth;
    const height = picture.naturalHeight;
    const layout = posterLayout(width, height, tiles.length);
    poster.width = layout.width;
    poster.height = layout.height;
    const context = poster.getContext("2d");
    if (!context) return;
    const total = galaxies?.filter((galaxy) => (!onlyGalaxies || isGalaxy(galaxy)) && (!onlyWithZ || galaxy.z !== null)).length ?? 0;
    const wcs = image.wcs ? resized(image.wcs, width, height) : null;
    const showGrid = grid;
    drawPoster(
      context,
      picture,
      tiles,
      {
        title: name,
        code,
        summary: `${integer(tiles.length)} von ${integer(total)} Galaxien${onlyWithZ ? " mit Rotverschiebung" : ""}, hellste zuerst`,
        copyright: author ? `© ${(image.dateObs ?? new Date().toISOString()).slice(0, 4)} ${author}` : "",
      },
      (rect, scale) => {
        if (!wcs || !showGrid) return;
        drawGrid(context, { rect, scale, cx: width / 2, cy: height / 2 }, wcs, [], null);
      },
    );
  });

  async function store() {
    if (!tiles.length) return;
    const canvas = view === "tafel" ? sheet : view === "uebersicht" ? overview : poster;
    const file = `${fileStem(name)}_galaxien_${view}_${stamp()}.png`;
    const path = await app.attempt(() => saveCanvas(canvas, folder, file));
    if (path) app.say(`Gespeichert: ${path}`, "info");
  }

  async function copySources() {
    if (await app.attempt(() => navigator.clipboard.writeText(fullText(USES)).then(() => true))) {
      app.say("Quellen kopiert. Füge sie in die Bildbeschreibung ein.", "info");
    }
  }

  const share = $derived(progress && progress.total ? progress.done / progress.total : 0);
</script>

<svelte:window onkeydowncapture={(event) => dialogKey(event, onclose)} />

<div class="hintergrund" role="presentation" onclick={(event) => event.target === event.currentTarget && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="galaxien-titel">
    <div class="bild">
      <canvas bind:this={poster} hidden={view !== "gesamt" || !tiles.length}></canvas>
      <canvas bind:this={sheet} hidden={view !== "tafel" || !tiles.length}></canvas>
      <canvas bind:this={overview} hidden={view !== "uebersicht" || !tiles.length}></canvas>
      {#if loadError}
        <p class="fehler">{loadError}</p>
      {:else if status?.ready && galaxies && picture && !tiles.length}
        <p class="leise">In diesem Bildfeld liegt keine Galaxie aus dem Katalog{onlyWithZ ? " mit Rotverschiebung" : ""}.</p>
      {:else if status?.ready && (!galaxies || !picture)}
        <p class="leise">Wird geladen …</p>
      {/if}
    </div>
    <div class="seite">
      <h2 id="galaxien-titel">Galaxien-Tafel</h2>
      {#if !status}
        <p class="leise">{loadError ? "Katalogstatus nicht verfügbar." : "…"}</p>
      {:else if !status.ready}
        <p class="erklaerung">
          Dafür braucht die App den Galaxienkatalog NED-LVS der NASA (gemeinfrei, jeweils neueste Fassung): rund 2,1 Mio.
          Galaxien mit Rotverschiebung bis etwa z = 0,2. Geladen werden einmal 1,2 GB, gespeichert bleiben rund 0,2 GB im
          Katalogordner der App. Dein Foto verlässt dabei den PC nicht.
        </p>
        {#if progress || status.loading}
          <div class="balken"><i style:width={`${share * 100}%`}></i></div>
          <p class="zahl leise">
            {progress && progress.total ? `${Math.round(progress.done / 1e6)} von ${Math.round(progress.total / 1e6)} MB` : "startet …"}
          </p>
          <button class="knopf" onclick={() => app.attempt(cancelGalaxyDownload)}>Abbrechen</button>
        {:else}
          <button class="knopf haupt" onclick={start}>Katalog laden (1,2 GB)</button>
        {/if}
      {:else}
        <p class="erklaerung">
          Je Galaxie ein Ausschnitt aus deinem Foto mit Name und Rotverschiebung, hellste zuerst. Daten: NED-LVS
          (Stand {status.version}), Cook et al. 2023, NASA/IPAC Extragalactic Database.
        </p>
        {#if galaxies}
          <p class="zahl leise">
            {integer(galaxies.length)} Objekte im Bildfeld, {integer(galaxies.filter((g) => g.z !== null).length)} mit
            Rotverschiebung, gezeigt {tiles.length}
          </p>
        {/if}
        <div class="wahl">
          <label><input type="radio" bind:group={view} value="gesamt" /> Gesamtübersicht</label>
          <label><input type="radio" bind:group={view} value="tafel" /> Tafel</label>
          <label><input type="radio" bind:group={view} value="uebersicht" /> Übersicht mit Nummern</label>
        </div>
        {#if view === "gesamt"}
          <label class="haken"><input type="checkbox" bind:checked={grid} /> Koordinatengitter</label>
        {/if}
        <label class="haken"><input type="checkbox" bind:checked={onlyWithZ} /> nur mit Rotverschiebung</label>
        <label class="haken" title="Ohne Infrarotquellen, Gruppen und Messfelder in großen Galaxien">
          <input type="checkbox" bind:checked={onlyGalaxies} /> nur Galaxien
        </label>
        <label class="zeile">
          <span class="etikett">Höchstens</span>
          <select class="feld" bind:value={limit}>
            {#each [60, 120, 240, 500] as count (count)}<option value={count}>{count} Galaxien</option>{/each}
          </select>
        </label>
        {#if tiles.length}
          <div class="quellen">
            <button class="knopf" title="Voller Text mit Links für die Bildbeschreibung" onclick={copySources}>Quellen kopieren</button>
          </div>
        {/if}
      {/if}
      <div class="knoepfe">
        <button class="knopf" onclick={onclose}>Schließen</button>
        {#if status?.ready}
          <button class="knopf haupt" onclick={store} disabled={!tiles.length}>Speichern …</button>
        {/if}
      </div>
    </div>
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
    display: grid;
    grid-template-columns: minmax(0, 1fr) 320px;
    grid-template-rows: minmax(0, 1fr);
    gap: 24px;
    width: min(1300px, calc(100vw - 48px));
    height: min(860px, calc(100vh - 60px));
    padding: 22px 24px;
    border: 1px solid var(--linie-hell);
    border-radius: 8px;
    background: var(--flaeche-hell);
    box-shadow: 0 20px 60px rgb(0 0 0 / 55%);
  }

  .bild {
    display: grid;
    place-items: start center;
    height: 100%;
    min-height: 0;
    overflow: auto;
  }

  canvas {
    width: 100%;
    height: auto;
  }

  canvas[hidden] {
    display: none;
  }

  .seite {
    display: flex;
    flex-direction: column;
    gap: 10px;
    overflow-y: auto;
  }

  h2 {
    font: 400 24px/1.25 var(--serif);
  }

  .erklaerung,
  .leise,
  .fehler {
    color: var(--grau);
    font-size: 13px;
  }

  .fehler {
    color: var(--rot);
  }

  .wahl {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    font-size: 13px;
  }

  .haken {
    display: flex;
    gap: 8px;
    font-size: 13px;
  }

  .zeile {
    display: grid;
    gap: 4px;
  }

  .balken {
    height: 4px;
    background: var(--linie);
  }

  .balken i {
    display: block;
    height: 100%;
    background: var(--gold);
  }

  .quellen {
    display: grid;
    justify-items: start;
    gap: 8px;
    padding-top: 10px;
    border-top: 1px solid var(--linie-hell);
  }

  .knoepfe {
    display: flex;
    justify-content: flex-end;
    gap: 12px;
    margin-top: auto;
    padding-top: 14px;
  }

  .haupt {
    border-color: var(--gold-matt);
    color: var(--gold);
  }
</style>
