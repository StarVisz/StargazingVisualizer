<script lang="ts">
  import { untrack } from "svelte";
  import { imageField } from "../lib/api";
  import { dialogKey, sizeCanvas } from "../lib/dialog";
  import { app } from "../lib/app.svelte";
  import { exportUrl, fileStem, loadImage, saveCanvas, stamp } from "../lib/export";
  import { loadLabelFonts } from "../lib/labels/draw";
  import { CATEGORIES, type Category } from "../lib/labels/engine";
  import { type Prepared, prepareField } from "../lib/labels/prepare";
  import { labelSettings } from "../lib/labels/settings.svelte";
  import { creditLines, fullText, shortLine, type Use, usesOfItems } from "../lib/quellen";
  import { resized } from "../lib/sky/wcs";
  import { type Box, drawNames } from "../lib/tafeln/annotationen";
  import type { Stage } from "../lib/tafeln/layout";
  import { NIGHT } from "../lib/tafeln/stil";
  import { outside, safeArea } from "../lib/teilen/seite";
  import { type FitMode, type Page, pageFor, placePicture, sharpness, type TargetId, targetOf, textScale } from "../lib/teilen/vorgaben";
  import type { ImageRow } from "../lib/types";
  import Blatt from "./teilen/Blatt.svelte";
  import Zielwahl from "./teilen/Zielwahl.svelte";

  interface Props {
    image: ImageRow;
    /** Name des Objekts, für den Dateinamen */
    name: string;
    /** Vorschlag für den Speicherort, meist der Projektordner */
    folder: string | null;
    onclose: () => void;
  }

  let { image, name, folder, onclose }: Props = $props();

  /** Lange Kante der gedachten Bildschirmfläche: kleiner heißt größere Schrift und weniger Namen. */
  const DENSITY = { gross: 1000, mittel: 1400, klein: 1900 } as const;
  /** Dasselbe für Ziele mit fester Schriftgröße, als Faktor auf `shortUnits`. */
  const FACTOR = { gross: 0.8, mittel: 1, klein: 1.3 } as const;

  let targetId = $state<TargetId>("3200");
  let mode = $state<FitMode>("fuellen");
  // Der Dialog gehört zu genau einem Bild, der Anfangswert genügt.
  // svelte-ignore state_referenced_locally
  let landscape = $state((image.width ?? 0) > (image.height ?? 0));
  let zoom = $state(1);
  let center = $state.raw<{ cx: number; cy: number } | null>(null);
  // svelte-ignore state_referenced_locally
  let labels = $state(Boolean(image.wcs));
  let outlines = $state(true);
  let density = $state<keyof typeof DENSITY>("mittel");
  let hidden = $state<Category[]>([...labelSettings.hidden]);
  let picture = $state.raw<{ key: string; element: HTMLImageElement; items: Prepared[] } | null>(null);
  let renderError = $state<string | null>(null);
  let drawn = $state.raw<{ names: number; labeled: boolean; uses: Use[] } | null>(null);
  let canvas = $state<HTMLCanvasElement>();

  const target = $derived(targetOf(targetId));
  const fixed = $derived(Boolean(target.size || target.print));
  /** Für feste Maße wird aus der vollen Auflösung zugeschnitten, sonst gleich in der Zielgröße geladen. */
  const loadSize = $derived(fixed ? 0 : target.longEdge);
  const loadKey = $derived(`${image.id}:${image.modifiedMs}:${image.wcsSource ?? ""}:${Boolean(image.wcs)}:${loadSize}`);
  const loaded = $derived(picture?.key === loadKey ? picture : null);

  let run = 0;
  $effect(() => {
    const key = loadKey;
    const [currentImage, size] = untrack(() => [image, loadSize] as const);
    const mine = ++run;
    renderError = null;
    void (async () => {
      try {
        const element = await loadImage(exportUrl(currentImage, size));
        if (mine !== run) return;
        let items: Prepared[] = [];
        if (currentImage.wcs) {
          const [field] = await Promise.all([imageField(currentImage.id), loadLabelFonts()]);
          if (field) items = prepareField(field, currentImage.wcs, element.naturalWidth, element.naturalHeight);
        }
        if (mine === run) picture = { key, element, items };
      } catch (error) {
        if (mine !== run) return;
        picture = null;
        renderError = (error instanceof Error && error.message ? error.message : String(error)) || "Bild ließ sich nicht zeichnen.";
        app.say(renderError);
      }
    })();
    return () => {
      if (mine === run) run++;
    };
  });

  const plan = $derived.by((): { page: Page; stage: Stage } | null => {
    if (!loaded) return null;
    const { naturalWidth: width, naturalHeight: height } = loaded.element;
    const page = pageFor(target, width, height, landscape);
    return { page, stage: placePicture(page, width, height, fixed ? mode : "fuellen", zoom, center) };
  });

  /** Quellenzeile unten rechts in der Fläche `area`. `box` ist ihr Platz in Pixeln der Seite. */
  function planCredits(context: CanvasRenderingContext2D, uses: Use[], area: { x: number; y: number; width: number; height: number }, k: number) {
    const font = (size: number) => `400 ${size}px "Inter Variable", "Segoe UI", sans-serif`;
    const measure = (text: string, size: number) => {
      context.font = font(size);
      return context.measureText(text).width;
    };
    // Am Handy ist die gedachte Fläche schmal: kleinere Schrift, sonst bedeckt die Angabe zu viel vom Bild.
    const { size, lines } = creditLines(uses, area.width / k - 24, target.upright || targetId === "verschicken" ? 9 : 12, measure, { most: 4, smallest: 8 });
    const textWidth = Math.max(0, ...lines.map((line) => measure(line, size)));
    const line = size + 4;
    const right = area.x + area.width;
    const bottom = area.y + area.height;
    const box: Box = [right - (textWidth + 16) * k, bottom - (lines.length * line + 8) * k, right, bottom];
    const draw = () => {
      context.save();
      // Dunkler Grund, damit die Zeile auch auf einem hellen Nebel lesbar bleibt.
      context.fillStyle = "rgb(8 10 17 / 62%)";
      context.fillRect(box[0], box[1], box[2] - box[0], box[3] - box[1]);
      context.translate(right - 8 * k, box[1] + 4 * k);
      context.scale(k, k);
      context.font = font(size);
      context.fillStyle = "rgb(236 230 218 / 88%)";
      context.textAlign = "right";
      context.textBaseline = "alphabetic";
      lines.forEach((text, index) => context.fillText(text, 0, (index + 1) * line - 4));
      context.restore();
    };
    return { box, draw };
  }

  $effect(() => {
    if (!canvas || !plan || !loaded) {
      drawn = null;
      return;
    }
    const { page, stage } = plan;
    const { element, items } = loaded;
    sizeCanvas(canvas, page.width, page.height);
    const context = canvas.getContext("2d");
    if (!context) return;
    context.fillStyle = NIGHT;
    context.fillRect(0, 0, page.width, page.height);
    const { rect, scale } = stage;
    context.save();
    context.beginPath();
    context.rect(rect.x, rect.y, rect.width, rect.height);
    context.clip();
    context.imageSmoothingQuality = "high";
    context.drawImage(
      element,
      rect.x + rect.width / 2 - stage.cx * scale,
      rect.y + rect.height / 2 - stage.cy * scale,
      element.naturalWidth * scale,
      element.naturalHeight * scale,
    );
    context.restore();

    const labeled = labels && Boolean(image.wcs);
    let names = 0;
    let uses: Use[] = [];
    if (labeled && image.wcs) {
      const k = target.shortUnits
        ? textScale(page, target.shortUnits * FACTOR[density])
        : Math.max(page.width, page.height) / DENSITY[density];
      // Schrift steht nur dort, wo Bild ist und nichts abgeschnitten oder verdeckt wird.
      const safe = safeArea(page);
      const x = Math.max(safe.x, rect.x);
      const y = Math.max(safe.y, rect.y);
      const area = {
        x,
        y,
        width: Math.min(safe.x + safe.width, rect.x + rect.width) - x,
        height: Math.min(safe.y + safe.height, rect.y + rect.height) - y,
      };
      const wcs = resized(image.wcs, element.naturalWidth, element.naturalHeight);
      const blocked = outside(page, area);
      // Platz für die längste mögliche Quellenzeile. Welche Quellen es werden, hängt erst von den gesetzten Namen ab.
      const possible = usesOfItems(items.filter((item) => !hidden.includes(item.category)));
      const free = possible.length ? [...blocked, planCredits(context, possible, area, k).box] : blocked;
      context.save();
      context.beginPath();
      context.rect(rect.x, rect.y, rect.width, rect.height);
      context.clip();
      const result = drawNames(context, stage, { items, circles: [], names: true, outlines, hidden }, wcs, free, k);
      context.restore();
      names = result.names;
      const shown = new Set(result.shown);
      uses = usesOfItems(items.filter((item) => shown.has(item.id)));
      if (uses.length) planCredits(context, uses, area, k).draw();
    }
    drawn = { names, labeled, uses };
  });

  const quality = $derived(plan && fixed ? sharpness(plan.page, plan.stage) : null);

  function pan(dx: number, dy: number) {
    if (!plan) return;
    center = { cx: plan.stage.cx - dx / plan.stage.scale, cy: plan.stage.cy - dy / plan.stage.scale };
  }

  function reset() {
    zoom = 1;
    center = null;
  }

  async function store() {
    if (!canvas || !drawn || !plan) return;
    const what = [drawn.labeled ? "beschriftet" : "", targetId === "voll" ? "" : targetId].filter(Boolean).join("_") || "export";
    const file = `${fileStem(name)}_${what}_${stamp()}.${target.file}`;
    const options = { file: target.file, dpi: plan.page.dpi, quality: target.print ? 0.97 : 0.95 };
    const sheet = canvas;
    const path = await app.attempt(() => saveCanvas(sheet, folder, file, options));
    if (path) app.say(`Gespeichert: ${path}`, "info");
  }

  async function copySources() {
    if (await app.attempt(() => navigator.clipboard.writeText(fullText(drawn?.uses ?? [])).then(() => true))) {
      app.say("Quellen kopiert. Füge sie in die Bildbeschreibung ein.", "info");
    }
  }

  function toggle(category: Category) {
    hidden = hidden.includes(category) ? hidden.filter((other) => other !== category) : [...hidden, category];
  }
</script>

<svelte:window onkeydowncapture={(event) => dialogKey(event, onclose)} />

<div class="hintergrund" role="presentation" onclick={(event) => event.target === event.currentTarget && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="export-titel">
    <div class="bild">
      <Blatt bind:canvas page={plan?.page ?? null} visible={Boolean(plan)} onpan={fixed && mode === "fuellen" ? pan : undefined} />
      {#if renderError}
        <p class="fehler">{renderError}</p>
      {:else if !plan}
        <p class="laedt">Wird gezeichnet …</p>
      {/if}
    </div>
    <div class="seite">
      <h2 id="export-titel">Bild exportieren</h2>
      <p class="erklaerung">
        Das Bild wie in der Vorschau gestreckt, wahlweise mit Namen und Umrissen. Die Datei enthält keinen Aufnahmeort.
      </p>

      <p class="etikett">Ziel</p>
      <Zielwahl bind:value={targetId} bind:landscape bind:mode page={plan?.page ?? null} sharpness={quality} onchange={reset} />
      {#if fixed && mode === "fuellen"}
        <label class="zeile">
          <span class="erklaerung">Zoom (Ausschnitt mit der Maus verschieben)</span>
          <input type="range" min="1" max="4" step="0.05" bind:value={zoom} />
        </label>
      {/if}

      <p class="etikett">Beschriftung</p>
      {#if image.wcs}
        <label class="haken"><input type="checkbox" bind:checked={labels} /> Namen</label>
        <label class="haken"><input type="checkbox" bind:checked={outlines} disabled={!labels} /> Umrisse</label>
        <div class="optionen">
          <label><input type="radio" bind:group={density} value="gross" disabled={!labels} /> große Schrift</label>
          <label><input type="radio" bind:group={density} value="mittel" disabled={!labels} /> mittel</label>
          <label><input type="radio" bind:group={density} value="klein" disabled={!labels} /> klein, mehr Namen</label>
        </div>
        <div class="arten">
          {#each CATEGORIES as [category, label] (category)}
            <label class="haken">
              <input type="checkbox" checked={!hidden.includes(category)} disabled={!labels} onchange={() => toggle(category)} />
              {label}
            </label>
          {/each}
        </div>
      {:else}
        <p class="erklaerung">Dieses Bild hat keine Himmelskoordinaten, deshalb ohne Namen.</p>
      {/if}

      {#if drawn?.labeled}
        <p class="zahl leise">{drawn.names} Namen</p>
      {/if}
      {#if drawn?.uses.length}
        <div class="quellen">
          <p class="leise">{shortLine(drawn.uses)}</p>
          <button class="knopf" title="Voller Text mit Links für die Bildbeschreibung" onclick={copySources}>Quellen kopieren</button>
        </div>
      {/if}
      <div class="knoepfe">
        <button class="knopf" onclick={onclose}>Schließen</button>
        <button class="knopf haupt" onclick={store} disabled={!drawn}>Speichern …</button>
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
    grid-template-columns: minmax(0, 1fr) 340px;
    grid-template-rows: minmax(0, 1fr);
    gap: 24px;
    width: min(1200px, calc(100vw - 48px));
    height: min(820px, calc(100vh - 60px));
    padding: 22px 24px;
    border: 1px solid var(--linie-hell);
    border-radius: 8px;
    background: var(--flaeche-hell);
    box-shadow: 0 20px 60px rgb(0 0 0 / 55%);
  }

  .bild {
    position: relative;
    display: grid;
    place-items: center;
    height: 100%;
    min-height: 0;
    overflow: hidden;
    background: var(--nacht);
    border-radius: 4px;
    /* Dialoghöhe minus Innenabstand */
    --blatt-hoehe: calc(min(820px, 100vh - 60px) - 48px);
  }

  .zeile {
    display: grid;
    gap: 4px;
  }


  .laedt,
  .fehler {
    position: absolute;
    color: var(--grau);
  }

  .fehler {
    color: var(--rot);
  }

  .seite {
    display: flex;
    flex-direction: column;
    gap: 8px;
    overflow-y: auto;
  }

  /* Die Spalte rollt, ihre Zeilen dürfen dabei nicht zusammengedrückt werden. */
  .seite > :global(*) {
    flex-shrink: 0;
  }

  h2 {
    font: 400 24px/1.25 var(--serif);
  }

  .erklaerung,
  .leise {
    color: var(--grau);
    font-size: 13px;
  }

  .etikett {
    margin-top: 10px;
  }

  .optionen,
  .arten {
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
