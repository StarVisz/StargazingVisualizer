<script lang="ts">
  import { untrack } from "svelte";
  import { imageField, solveImage } from "../lib/api";
  import { app } from "../lib/app.svelte";
  import { dialogOpen } from "../lib/dialog";
  import {
    FONT_DETAIL,
    FONT_NAME,
    FONT_PROMINENT,
    drawOutlines,
    drawPlacements,
    measureLabel,
  } from "../lib/labels/draw";
  import {
    CATEGORIES,
    type DrawnLabel,
    type Frame,
    type LabelItem,
    type TextSize,
    labelAt,
    placeLabels,
  } from "../lib/labels/engine";
  import { type Prepared, prepareField } from "../lib/labels/prepare";
  import { labelSettings } from "../lib/labels/settings.svelte";
  import { resized, scaleArcsec } from "../lib/sky/wcs";
  import { actionOf, typing } from "../lib/tasten";
  import type { ImageRow } from "../lib/types";
  import ObjectPanel from "./ObjectPanel.svelte";
  import type { ViewerState } from "./Viewer.svelte";

  let { image, view, projectId }: { image: ImageRow; view: ViewerState; projectId: number } = $props();

  const FADE_IN = 200;
  const FADE_OUT = 300;

  /** Ein sichtbarer oder gerade verblassender Name */
  interface Shown extends DrawnLabel {
    target: number;
  }

  let canvas: HTMLCanvasElement;
  let items = $state.raw<Prepared[]>([]);
  let status = $state<string | null>(null);
  let menuOpen = $state(false);
  let solving = $state(false);
  let count = $state(0);
  let loadedImageKey = "";
  let loadRun = 0;
  let degPerPixel = 1;
  let previous = new Map<string, number>();
  const shown = new Map<string, Shown>();
  const outlines = new Map<string, { item: LabelItem; alpha: number; target: number }>();
  const textSizes = new Map<string, TextSize>();
  let animation = 0;
  let lastTime = 0;
  let dirty = true;

  void document.fonts
    .load(FONT_PROMINENT)
    .then(() => Promise.all([document.fonts.load(FONT_NAME), document.fonts.load(FONT_DETAIL)]))
    .then(() => {
      textSizes.clear();
      dirty = true;
      schedule();
    });

  // Nur echte Änderungen an Bild, Maßen, Katalog oder Einlesestand lösen ein (erneutes) Laden aus, nicht Pan/Zoom.
  const imageKey = $derived(
    view.imageWidth && view.imageHeight
      ? `${image.id}:${image.modifiedMs}:${image.wcsSource ?? ""}:${Boolean(image.wcs)}:${view.imageWidth}x${view.imageHeight}`
      : "",
  );
  const loadTrigger = $derived(imageKey ? `${imageKey}|${app.catalogReady ? 1 : 0}|${app.revision}` : "");

  $effect(() => {
    const trigger = loadTrigger;
    const key = imageKey;
    if (!trigger || !key || key === loadedImageKey) return;
    const current = untrack(() => image);
    const width = untrack(() => view.imageWidth);
    const height = untrack(() => view.imageHeight);
    const mine = ++loadRun;
    untrack(() => void load(mine, key, current, width, height));
    return () => {
      if (mine === loadRun) loadRun++;
    };
  });

  $effect(() => {
    void [view.zoom, view.x, view.y, view.width, view.height, items, labelSettings.enabled, labelSettings.hidden];
    untrack(() => {
      dirty = true;
      schedule();
    });
  });

  $effect(() => () => cancelAnimationFrame(animation));

  // Klick auf eine Markierung oder einen Namen öffnet das Objektfenster, Klick daneben schließt es.
  let selected = $state.raw<Prepared | null>(null);
  let handledClick = 0;
  $effect(() => {
    const click = view.click;
    if (!click || click.seq === handledClick) return;
    handledClick = click.seq;
    untrack(() => (selected = labelAt(shown.values(), currentFrame(), click.x, click.y) as Prepared | null));
  });

  async function load(mine: number, key: string, current: ImageRow, width: number, height: number) {
    loadedImageKey = "";
    items = [];
    selected = null;
    shown.clear();
    outlines.clear();
    previous = new Map();
    status = null;
    if (!current.wcs) {
      status = "ohne Himmelskoordinaten";
      loadedImageKey = key;
      return;
    }
    const wcs = current.wcs.width === width ? current.wcs : resized(current.wcs, width, height);
    degPerPixel = scaleArcsec(wcs) / 3600;
    try {
      const field = await imageField(current.id);
      if (mine !== loadRun) return;
      if (!field) {
        status = "Objektkatalog fehlt";
        return;
      }
      items = prepareField(field, current.wcs, width, height);
      loadedImageKey = key;
    } catch (error) {
      if (mine === loadRun) status = `nicht verfügbar: ${error}`;
    }
  }

  function measure(item: LabelItem, prominent: boolean): TextSize {
    const key = `${item.id}|${prominent}`;
    const known = textSizes.get(key);
    if (known) return known;
    const size = measureLabel(item, prominent);
    textSizes.set(key, size);
    return size;
  }

  function currentFrame(): Frame {
    return { ...view, degPerPixel };
  }

  function schedule() {
    if (!animation) animation = requestAnimationFrame(tick);
  }

  function tick(time: number) {
    animation = 0;
    const step = lastTime ? Math.min(100, time - lastTime) : 16;
    lastTime = time;
    if (dirty) relayout();
    let moving = false;
    for (const [id, entry] of shown) {
      moving = fade(entry, step) || moving;
      if (entry.alpha === 0 && entry.target === 0) shown.delete(id);
    }
    for (const [id, entry] of outlines) {
      moving = fade(entry, step) || moving;
      if (entry.alpha === 0 && entry.target === 0) outlines.delete(id);
    }
    draw();
    if (moving) schedule();
    else lastTime = 0;
  }

  function fade(entry: { alpha: number; target: number }, step: number): boolean {
    if (entry.alpha === entry.target) return false;
    const rising = entry.target > entry.alpha;
    const delta = step / (rising ? FADE_IN : FADE_OUT);
    entry.alpha = rising ? Math.min(entry.target, entry.alpha + delta) : Math.max(entry.target, entry.alpha - delta);
    return true;
  }

  function relayout() {
    dirty = false;
    for (const entry of shown.values()) entry.target = 0;
    for (const entry of outlines.values()) entry.target = 0;
    if (!labelSettings.enabled || !items.length || !view.width) {
      count = 0;
      return;
    }
    const frame = currentFrame();
    const { placements, outlined } = placeLabels(items, frame, previous, new Set(labelSettings.hidden), measure);
    previous = new Map(placements.map((placement) => [placement.item.id, placement.anchor]));
    count = placements.length;
    // Für Prüfskripte: wo die Markierungen gerade stehen.
    canvas.dataset.namen = JSON.stringify(
      placements.map(({ item, sx, sy }) => ({ name: item.name, x: Math.round(sx), y: Math.round(sy) })),
    );
    for (const placement of placements) {
      const { sx, sy, box } = placement;
      const offset: [number, number, number, number] = [box[0] - sx, box[1] - sy, box[2] - sx, box[3] - sy];
      const entry = shown.get(placement.item.id);
      if (entry) Object.assign(entry, { placement, offset, target: 1 });
      else shown.set(placement.item.id, { placement, offset, alpha: 0, target: 1 });
    }
    const placed = new Set(placements.map((placement) => placement.item.id));
    for (const item of items) {
      // Echte Umrisse ab der Schwelle, Ellipsen nur zu sichtbaren Namen.
      if (!item.shapes.length || !(item.contour ? outlined.has(item.id) : placed.has(item.id))) continue;
      const entry = outlines.get(item.id);
      if (entry) entry.target = 1;
      else outlines.set(item.id, { item, alpha: 0, target: 1 });
    }
  }

  function draw() {
    const ratio = window.devicePixelRatio || 1;
    const width = Math.round(view.width * ratio);
    const height = Math.round(view.height * ratio);
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width;
      canvas.height = height;
    }
    const context = canvas.getContext("2d");
    if (!context) return;
    context.setTransform(ratio, 0, 0, ratio, 0, 0);
    context.clearRect(0, 0, view.width, view.height);
    const frame = currentFrame();
    drawOutlines(context, frame, outlines.values());
    drawPlacements(context, frame, shown.values());
  }

  async function solve() {
    solving = true;
    const report = await app.attempt(() => solveImage(image.id, projectId));
    solving = false;
    if (!report) return;
    const how = report.method === "seiza" ? "mit seiza" : "mit Siril";
    app.say(`Koordinaten bestimmt ${how} in ${report.seconds.toFixed(1).replace(".", ",")} s`, "info");
    await app.refresh();
  }

  function onKey(event: KeyboardEvent) {
    if (actionOf("bild", event) !== "beschriftung" || typing(event) || dialogOpen()) return;
    event.preventDefault();
    labelSettings.toggle();
  }
</script>

<svelte:window onkeydown={onKey} />

<canvas bind:this={canvas} class="flaeche"></canvas>

{#if selected}
  <ObjectPanel item={selected} onclose={() => (selected = null)} />
{/if}

<div class="schalter">
  <button class:an={labelSettings.enabled} onclick={() => labelSettings.toggle()} title="Namen und Umrisse (B)">
    Beschriftung
  </button>
  <button class="pfeil" class:offen={menuOpen} onclick={() => (menuOpen = !menuOpen)} aria-label="Objektarten wählen">
    ▾
  </button>
  {#if !image.wcs}
    <button class="loesen" onclick={solve} disabled={solving} title="Plate Solving: Sterne erkennen und mit dem Katalog abgleichen">
      {solving ? "Koordinaten werden bestimmt …" : "Koordinaten bestimmen"}
    </button>
  {:else if status}
    <span class="stand">{status}</span>
  {:else if labelSettings.enabled && items.length}
    <span class="stand zahl">{count} {count === 1 ? "Name" : "Namen"}</span>
  {/if}
  {#if menuOpen}
    <div class="menue">
      {#each CATEGORIES as [category, label] (category)}
        <label>
          <input
            type="checkbox"
            checked={!labelSettings.hidden.includes(category)}
            onchange={() => labelSettings.toggleCategory(category)}
          />
          {label}
        </label>
      {/each}
    </div>
  {/if}
</div>

<style>
  .flaeche {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }

  .schalter {
    position: absolute;
    top: 10px;
    left: 10px;
    display: flex;
    align-items: center;
    gap: 6px;
    pointer-events: auto;
  }

  .schalter > button {
    height: 28px;
    padding: 0 10px;
    border: 1px solid var(--linie-hell);
    border-radius: 5px;
    background: rgb(8 10 17 / 78%);
    font-size: 12px;
    opacity: 0.75;
  }

  .schalter > button:hover,
  .schalter > button.an {
    opacity: 1;
  }

  .schalter > button.an {
    border-color: var(--gold);
    background: rgb(210 174 109 / 18%);
    color: var(--gold);
  }

  .schalter > .loesen {
    border-color: var(--gold-matt);
    opacity: 1;
  }

  .pfeil {
    width: 28px;
    padding: 0 !important;
  }

  .pfeil.offen {
    color: var(--gold);
  }

  .stand {
    color: var(--grau);
    font-size: 11.5px;
    text-shadow: 0 0 4px var(--nacht);
  }

  .menue {
    position: absolute;
    top: 34px;
    left: 0;
    display: grid;
    gap: 6px;
    padding: 10px 14px;
    border: 1px solid var(--linie-hell);
    border-radius: 6px;
    background: rgb(8 10 17 / 92%);
    font-size: 12.5px;
  }

  .menue label {
    display: flex;
    align-items: center;
    gap: 8px;
    cursor: pointer;
  }

  .menue input {
    accent-color: var(--gold);
  }
</style>
