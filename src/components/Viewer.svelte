<script lang="ts" module>
  /** Was eine Überlagerung (Beschriftung) braucht, um Bildpunkte auf den Bildschirm zu bringen. */
  export interface ViewerState {
    /** Bildschirmpunkte (CSS-Pixel) je Bildpixel */
    zoom: number;
    /** Bildpunkt an der oberen linken Ecke */
    x: number;
    y: number;
    /** Größe der Fläche in CSS-Pixeln */
    width: number;
    height: number;
    /** Größe des Bildes in Pixeln */
    imageWidth: number;
    imageHeight: number;
    /** Letzter Klick ohne Ziehen in CSS-Pixeln der Fläche; `seq` zählt hoch. */
    click: { x: number; y: number; seq: number } | null;
  }
</script>

<script lang="ts">
  import { onMount, untrack, type Snippet } from "svelte";
  import { imageStretch, pixelUrl, previewUrl, type StretchInfo } from "../lib/api";
  import { app } from "../lib/app.svelte";
  import { dialogOpen } from "../lib/dialog";
  import { actionOf, typing } from "../lib/tasten";
  import type { ImageRow } from "../lib/types";
  import { TileLoader } from "../lib/viewer/loader";
  import { Renderer, type View } from "../lib/viewer/renderer";
  import { type TileKey, levelForZoom, overviewLevel, tileId, visibleTiles } from "../lib/viewer/tiles";

  let {
    image,
    expanded = $bindable(false),
    overlay,
  }: { image: ImageRow; expanded?: boolean; overlay?: Snippet<[ViewerState]> } = $props();

  const OUTDATED = "Diese Datei wurde gerade neu gespeichert. Die App liest sie neu ein …";
  const STILL_OUTDATED = "Diese Datei wird wohl noch geschrieben. Sie erscheint hier, sobald die App sie neu eingelesen hat.";
  /** So oft stößt der Betrachter das Einlesen an, bevor er aufs nächste wartet. */
  const RECHECKS = 5;
  /** Stärkste Vergrößerung: Gerätepixel je Bildpixel */
  const MAX_SCALE = 32;

  let host: HTMLDivElement;
  let canvas: HTMLCanvasElement;
  let renderer: Renderer | null = null;
  let loader: TileLoader | null = null;
  let overview: TileKey[] = [];
  let topLevel = 0;
  let opened = 0;
  let frame = 0;
  let drag: { x: number; y: number; distance: number } | null = null;

  let dpr = $state(window.devicePixelRatio || 1);
  let surface = $state({ width: 0, height: 0 });
  let size = $state({ width: 0, height: 0 });
  let view = $state<View>({ scale: 1, x: 0, y: 0 });
  let fits = $state(false);
  let stretchOn = $state(false);
  let linked = $state(false);
  let stretchInfo = $state.raw<StretchInfo | null>(null);
  let status = $state<string | null>(null);
  /** Bleibt stehen, auch wenn danach noch Kacheln ankommen. */
  let stretchProblem: string | null = null;
  let loading = $state(false);
  let dragging = $state(false);
  let click = $state<{ x: number; y: number; seq: number } | null>(null);
  /** Millisekunden vom Öffnen bis zur vollständigen Übersicht, für Messungen. */
  let overviewMs = $state<number | null>(null);
  let openedAt = 0;
  let cursor = $state<{ x: number; y: number; values: number[] | null } | null>(null);

  const isFits = (path: string) => /\.(fits?|fts)$/i.test(path);
  const isRaster = (path: string) => /\.(jpe?g|png)$/i.test(path);

  onMount(() => {
    try {
      renderer = new Renderer(canvas);
    } catch (error) {
      status = error instanceof Error ? error.message : String(error);
      return;
    }
    const observer = new ResizeObserver(() => resize());
    observer.observe(host);
    resize();
    untrack(() => open(image));
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
      loader?.dispose();
      renderer?.dispose();
      renderer = null;
    };
  });

  // Anderes Bild gewählt, oder dasselbe wurde überschrieben. Nach jedem Einlesen kommt ein neues Objekt, meist mit
  // derselben Fassung: Dann bleibt alles stehen.
  let shownId = 0;
  let shownVersion = "";
  /** Auf der Platte liegt schon eine andere Fassung als die gezeigte. */
  let stale = false;
  let rechecks = 0;
  const versionOf = (row: ImageRow) => `${row.id}|${row.modifiedMs}|${row.sizeBytes}`;
  $effect(() => {
    const current = image;
    if (!renderer) return;
    if (versionOf(current) !== shownVersion) {
      rechecks = 0;
      untrack(() => open(current));
    } else if (stale) {
      // Das Einlesen kam zu früh oder war an dieser Datei schon vorbei.
      untrack(recheck);
    }
  });

  $effect(() => {
    void [view.scale, view.x, view.y, stretchOn, linked, stretchInfo];
    untrack(schedule);
  });

  function resize() {
    const ratio = window.devicePixelRatio || 1;
    const { clientWidth, clientHeight } = host;
    const fitted = size.width > 0 && Math.abs(view.scale - fitScale()) < 1e-6;
    dpr = ratio;
    surface = { width: clientWidth, height: clientHeight };
    canvas.width = Math.max(1, Math.round(clientWidth * ratio));
    canvas.height = Math.max(1, Math.round(clientHeight * ratio));
    if (fitted || view.scale === 0) fit();
    schedule();
  }

  async function open(current: ImageRow) {
    if (!renderer) return;
    // Eine neue Fassung mit denselben Maßen behält den Ausschnitt, so sieht man, was sich geändert hat.
    const before = current.id === shownId ? { ...size } : null;
    const place = () => {
      if (before?.width !== size.width || before.height !== size.height) fit();
    };
    shownId = current.id;
    shownVersion = versionOf(current);
    stale = false;
    // Bis die neuen Maße feststehen, säße die Beschriftung auf den alten.
    size = { width: 0, height: 0 };
    const ticket = ++opened;
    loader?.dispose();
    loader = null;
    renderer.clear();
    stretchInfo = null;
    stretchProblem = null;
    cursor = null;
    status = null;
    overviewMs = null;
    openedAt = performance.now();
    fits = isFits(current.relPath);
    loading = true;

    if (fits) {
      if (!current.width || !current.height) {
        status = "Die Maße dieses Bildes sind unbekannt.";
        loading = false;
        return;
      }
      size = { width: current.width, height: current.height };
      topLevel = overviewLevel(size.width, size.height);
      overview = visibleTiles(size.width, size.height, topLevel, {
        x0: 0,
        y0: 0,
        x1: size.width - 1,
        y1: size.height - 1,
      });
      loader = new TileLoader(
        renderer,
        (key) => pixelUrl(current, `${key.level}/${key.x}/${key.y}`),
        size,
        () => ticket === opened && changed(),
      );
      loader.pin(overview);
      place();
      requestTiles();
      imageStretch(current.id)
        .then((info) => {
          if (ticket !== opened) return;
          if (info) stretchInfo = info;
          else outdated();
        })
        .catch((error) => {
          if (ticket !== opened || loader?.stale) return;
          stretchProblem = `Autostretch nicht verfügbar: ${error}`;
          status ??= stretchProblem;
        });
      return;
    }

    try {
      const url = isRaster(current.relPath) ? pixelUrl(current, "original") : previewUrl(current, 3200);
      const response = await fetch(url);
      if (response.status === 409) {
        if (ticket === opened) outdated();
        return;
      }
      if (!response.ok) throw new Error(await response.text());
      const bitmap = await createImageBitmap(await response.blob(), { imageOrientation: "from-image" });
      if (ticket !== opened || !renderer) return bitmap.close();
      renderer.addBitmap("bild", bitmap);
      size = { width: bitmap.width, height: bitmap.height };
      bitmap.close();
      place();
      overviewMs = Math.round(performance.now() - openedAt);
    } catch (error) {
      if (ticket === opened) status = `Bild nicht lesbar: ${error instanceof Error ? error.message : error}`;
    } finally {
      if (ticket === opened) loading = false;
      schedule();
    }
  }

  function changed() {
    loading = loader?.busy ?? false;
    if (overviewMs === null && renderer && overview.every((key) => renderer!.has(tileId(key)))) {
      overviewMs = Math.round(performance.now() - openedAt);
    }
    if (loader?.stale) outdated();
    else status = loader?.error ?? stretchProblem;
    schedule();
  }

  /** Die Datei ist nicht mehr die, die der Index kennt. Mit dem nächsten Einlesen kommt hier die neue Fassung an. */
  function outdated() {
    stale = true;
    status = OUTDATED;
    app.fileChanged();
  }

  function recheck() {
    rechecks += 1;
    if (rechecks < RECHECKS) app.fileChanged();
    else status = STILL_OUTDATED;
  }

  function fitScale(): number {
    if (!size.width || !size.height) return 1;
    return Math.min(canvas.width / size.width, canvas.height / size.height);
  }

  function fit() {
    const scale = fitScale();
    view = {
      scale,
      x: (size.width - canvas.width / scale) / 2,
      y: (size.height - canvas.height / scale) / 2,
    };
  }

  /** Vergrößert um `factor` um den Gerätepunkt (px, py). */
  function zoomAt(px: number, py: number, factor: number) {
    const scale = Math.min(MAX_SCALE, Math.max(fitScale() * 0.5, view.scale * factor));
    const ix = view.x + px / view.scale;
    const iy = view.y + py / view.scale;
    view = { scale, x: ix - px / scale, y: iy - py / scale };
  }

  function actualSize(px = canvas.width / 2, py = canvas.height / 2) {
    zoomAt(px, py, 1 / view.scale);
  }

  function visibleRect() {
    return {
      x0: view.x,
      y0: view.y,
      x1: view.x + canvas.width / view.scale,
      y1: view.y + canvas.height / view.scale,
    };
  }

  function requestTiles() {
    if (!loader) return;
    const level = levelForZoom(view.scale, topLevel);
    const fine = level < topLevel ? visibleTiles(size.width, size.height, level, visibleRect()) : [];
    loader.request([...overview, ...fine]);
    loading = loader.busy;
  }

  function schedule() {
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      draw();
    });
  }

  function draw() {
    if (!renderer) return;
    let order = ["bild"];
    if (fits) {
      requestTiles();
      const level = levelForZoom(view.scale, topLevel);
      const rect = visibleRect();
      order = overview.map(tileId);
      for (let l = topLevel - 1; l >= level; l--) {
        order.push(...visibleTiles(size.width, size.height, l, rect).map(tileId));
      }
    }
    const params = stretchOn && stretchInfo ? (linked ? stretchInfo.linked : stretchInfo.unlinked) : null;
    renderer.draw(view, order, params);
  }

  function devicePoint(event: MouseEvent | PointerEvent): [number, number] {
    const box = canvas.getBoundingClientRect();
    return [(event.clientX - box.left) * dpr, (event.clientY - box.top) * dpr];
  }

  function onWheel(event: WheelEvent) {
    event.preventDefault();
    const [px, py] = devicePoint(event);
    const delta = event.deltaMode === 1 ? event.deltaY * 40 : event.deltaY;
    zoomAt(px, py, Math.exp(-delta * 0.0015));
  }

  function onPointerDown(event: PointerEvent) {
    if (event.button !== 0) return;
    canvas.setPointerCapture(event.pointerId);
    drag = { x: event.clientX, y: event.clientY, distance: 0 };
  }

  function onPointerMove(event: PointerEvent) {
    if (drag) {
      const dx = event.clientX - drag.x;
      const dy = event.clientY - drag.y;
      drag.distance += Math.hypot(dx, dy);
      if (drag.distance > 3) dragging = true;
      drag.x = event.clientX;
      drag.y = event.clientY;
      view = { ...view, x: view.x - (dx * dpr) / view.scale, y: view.y - (dy * dpr) / view.scale };
    }
    const [px, py] = devicePoint(event);
    const x = view.x + px / view.scale;
    const y = view.y + py / view.scale;
    const inside = x >= 0 && y >= 0 && x < size.width && y < size.height;
    cursor = inside ? { x, y, values: loader?.sample(x, y) ?? null } : null;
  }

  function onPointerUp(event: PointerEvent) {
    canvas.releasePointerCapture(event.pointerId);
    if (drag && drag.distance <= 3) {
      const box = canvas.getBoundingClientRect();
      click = { x: event.clientX - box.left, y: event.clientY - box.top, seq: (click?.seq ?? 0) + 1 };
    }
    drag = null;
    dragging = false;
  }

  function onDoubleClick(event: MouseEvent) {
    const [px, py] = devicePoint(event);
    if (Math.abs(view.scale - 1) < 1e-3) fit();
    else actualSize(px, py);
  }

  function toggleStretch() {
    if (fits) stretchOn = !stretchOn;
  }

  function onKey(event: KeyboardEvent) {
    const action = actionOf("bild", event);
    // Die Beschriftung schaltet `Labels.svelte`, das über dem Bild liegt.
    if (!action || action === "beschriftung" || typing(event) || dialogOpen()) return;
    const run: Record<typeof action, () => void> = {
      strecken: toggleStretch,
      kanaele: () => (linked = !linked),
      einpassen: fit,
      original: () => actualSize(),
      naeher: () => zoomAt(canvas.width / 2, canvas.height / 2, 1.25),
      weiter: () => zoomAt(canvas.width / 2, canvas.height / 2, 0.8),
      vollbild: () => (expanded = !expanded),
    };
    event.preventDefault();
    run[action]();
  }

  /** Esc verlässt zuerst das Vollbild. Ohne das ginge es zugleich zurück zur Bibliothek. */
  function leaveFull(event: KeyboardEvent) {
    if (event.key !== "Escape" || !expanded || dialogOpen()) return;
    event.stopImmediatePropagation();
    expanded = false;
  }

  const percent = $derived(Math.round(view.scale * 100));
  const format = (value: number) =>
    Number.isNaN(value) ? "–" : value.toLocaleString("de-DE", { maximumSignificantDigits: 5 });
  const overlayState = $derived<ViewerState>({
    zoom: view.scale / dpr,
    x: view.x,
    y: view.y,
    width: surface.width,
    height: surface.height,
    imageWidth: size.width,
    imageHeight: size.height,
    click,
  });
</script>

<svelte:window onkeydown={onKey} onkeydowncapture={leaveFull} />

<div class="viewer" bind:this={host} data-laedt={loading} data-uebersicht-ms={overviewMs}>
  <canvas
    bind:this={canvas}
    class:zieht={dragging}
    onwheel={onWheel}
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={onPointerUp}
    onpointerleave={() => (cursor = null)}
    ondblclick={onDoubleClick}
  ></canvas>

  {#if overlay && size.width}
    <div class="ueber">{@render overlay(overlayState)}</div>
  {/if}

  <div class="werkzeuge">
    {#if fits}
      <button class:an={stretchOn} onclick={toggleStretch} disabled={!stretchInfo} title="Autostretch nach Siril (A)">
        Autostretch
      </button>
      <button
        onclick={() => (linked = !linked)}
        disabled={!stretchOn}
        title="Kanäle gemeinsam oder einzeln strecken (L)"
      >
        {linked ? "Kanäle gekoppelt" : "Kanäle getrennt"}
      </button>
    {/if}
    <button onclick={fit} title="Ganzes Bild (0)">Einpassen</button>
    <button onclick={() => actualSize()} title="Ein Bildpixel je Bildschirmpixel (1)" class="zahl">{percent} %</button>
    <button onclick={() => (expanded = !expanded)} title="Vollbild (F)">{expanded ? "Verkleinern" : "Vollbild"}</button>
  </div>

  {#if status}
    <p class="meldung">{status}</p>
  {:else if fits && stretchInfo?.linear && !stretchOn}
    <p class="hinweis">Noch lineares Bild: Autostretch (A) macht die Details sichtbar</p>
  {/if}

  <p class="unten zahl">
    {#if cursor}
      <span>x {Math.floor(cursor.x)} · y {Math.floor(cursor.y)}</span>
      {#if cursor.values}
        <span>
          {#if cursor.values.length === 3}
            R {format(cursor.values[0]!)} · G {format(cursor.values[1]!)} · B {format(cursor.values[2]!)}
          {:else}
            Wert {format(cursor.values[0]!)}
          {/if}
        </span>
      {/if}
    {/if}
    {#if loading}<span class="laedt">lädt …</span>{/if}
  </p>
</div>

<style>
  .viewer {
    position: relative;
    width: 100%;
    height: 100%;
    min-height: 0;
    overflow: hidden;
    border-radius: 4px;
    background: var(--nacht);
  }

  canvas {
    display: block;
    width: 100%;
    height: 100%;
    cursor: crosshair;
    touch-action: none;
  }

  canvas.zieht {
    cursor: grabbing;
  }

  .ueber {
    position: absolute;
    inset: 0;
    pointer-events: none;
  }

  .werkzeuge {
    position: absolute;
    top: 10px;
    right: 10px;
    display: flex;
    gap: 6px;
    opacity: 0.55;
    transition: opacity 0.15s;
  }

  .viewer:hover .werkzeuge {
    opacity: 1;
  }

  .werkzeuge button {
    height: 28px;
    padding: 0 10px;
    border: 1px solid var(--linie-hell);
    border-radius: 5px;
    background: rgb(8 10 17 / 78%);
    font-size: 12px;
  }

  .werkzeuge button:hover:not(:disabled) {
    border-color: var(--gold);
    color: var(--gold);
  }

  .werkzeuge button.an {
    border-color: var(--gold);
    background: rgb(210 174 109 / 18%);
    color: var(--gold);
  }

  .meldung,
  .hinweis {
    position: absolute;
    left: 50%;
    bottom: 40px;
    max-width: 80%;
    padding: 6px 14px;
    border-radius: 999px;
    background: rgb(8 10 17 / 82%);
    font-size: 12.5px;
    transform: translateX(-50%);
  }

  .hinweis {
    border: 1px solid var(--linie-hell);
    color: var(--creme);
  }

  .meldung {
    border: 1px solid var(--rot);
    color: var(--rot);
  }

  .unten {
    position: absolute;
    left: 10px;
    bottom: 8px;
    display: flex;
    gap: 14px;
    color: var(--grau);
    font: 11.5px/1.4 var(--mono);
    pointer-events: none;
    text-shadow: 0 0 4px var(--nacht);
  }

  .laedt {
    color: var(--gold-matt);
  }
</style>
