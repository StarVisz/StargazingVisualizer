<script lang="ts">
  import { untrack } from "svelte";
  import { getProject, previewUrl } from "../lib/api";
  import { app, title } from "../lib/app.svelte";
  import { type Alignment, align } from "../lib/compare";
  import { dialogKey } from "../lib/dialog";
  import { loadImage } from "../lib/export";
  import type { ImageRow, Project, ProjectDetail } from "../lib/types";
  import ComparePanelDialog from "./ComparePanelDialog.svelte";

  interface Props {
    project: Project;
    images: ImageRow[];
    image: ImageRow;
    /** Andere Ordner desselben Objekts */
    siblings: Project[];
    /** Vorschlag für den Speicherort der Tafel */
    folder: string | null;
    onclose: () => void;
  }

  let { project, images, image, siblings, folder, onclose }: Props = $props();

  interface Choice {
    key: string;
    label: string;
    image: ImageRow;
    project: Project;
  }

  type Mode = "schieben" | "blenden" | "blinken";
  const fileName = (row: ImageRow) => row.relPath.split("/").at(-1) ?? row.relPath;

  let choices = $state.raw<Choice[]>([]);
  let chosen = $state("");
  let mode = $state<Mode>("schieben");
  let split = $state(0.5);
  let blend = $state(0.5);
  let showB = $state(true);
  let pictures = $state.raw<{ a: HTMLImageElement; b: HTMLImageElement; alignment: Alignment | null } | null>(null);
  let loadError = $state<string | null>(null);
  let canvas: HTMLCanvasElement;

  let collectRun = 0;
  $effect(() => {
    const currentImage = image;
    const currentImages = images;
    const currentSiblings = siblings;
    const mine = ++collectRun;
    void (async () => {
      const own = currentImages
        .filter((row) => row.wcs && row.id !== currentImage.id)
        .map((row) => ({ key: `${row.id}`, label: `${fileName(row)}`, image: row, project }));
      const others: Choice[] = [];
      for (const sibling of currentSiblings) {
        let detail: ProjectDetail;
        try {
          detail = await getProject(sibling.id);
        } catch (error) {
          if (mine !== collectRun) return;
          app.say(String(error));
          continue;
        }
        if (mine !== collectRun) return;
        for (const row of detail.images) {
          if (row.wcs) others.push({ key: `${row.id}`, label: `${title(sibling).name} · ${fileName(row)}`, image: row, project: sibling });
        }
      }
      if (mine !== collectRun) return;
      const next = [...own, ...others];
      choices = next;
      const currentChosen = untrack(() => chosen);
      if (!next.some((choice) => choice.key === currentChosen)) chosen = next[0]?.key ?? "";
    })();
    return () => {
      if (mine === collectRun) collectRun++;
    };
  });

  const choice = $derived(choices.find((entry) => entry.key === chosen) ?? null);
  const partner = $derived(choice?.image ?? null);
  let panel = $state(false);
  const versionOf = (row: ImageRow) => `${row.id}:${row.modifiedMs}:${row.wcsSource ?? ""}:${Boolean(row.wcs)}`;
  /** Nach jedem Einlesen kommen neue Objekte, meist mit denselben Fassungen: Dann bleibt das Bild stehen. */
  const pairKey = $derived(partner ? `${versionOf(image)}|${versionOf(partner)}` : "");

  let loadRun = 0;
  $effect(() => {
    void pairKey;
    const [currentImage, other] = untrack(() => [image, partner] as const);
    const mine = ++loadRun;
    pictures = null;
    loadError = null;
    if (!other || !currentImage.wcs || !other.wcs) return;
    const wcsA = currentImage.wcs;
    const wcsB = other.wcs;
    void Promise.all([loadImage(previewUrl(currentImage, 3200)), loadImage(previewUrl(other, 3200))])
      .then(([a, b]) => {
        if (mine !== loadRun) return;
        const alignment = align(wcsA, [a.naturalWidth, a.naturalHeight], wcsB, [b.naturalWidth, b.naturalHeight]);
        pictures = { a, b, alignment };
      })
      .catch((error) => {
        if (mine !== loadRun) return;
        const message = error instanceof Error && error.message ? error.message : String(error);
        loadError = message || "Bilder ließen sich nicht laden.";
        app.say(loadError);
      });
    return () => {
      if (mine === loadRun) loadRun++;
    };
  });

  // Blinken: alle 0,7 s umschalten.
  $effect(() => {
    if (mode !== "blinken") {
      showB = true;
      return;
    }
    const timer = setInterval(() => (showB = !showB), 700);
    return () => clearInterval(timer);
  });

  $effect(() => {
    if (!pictures) return;
    const { a, b, alignment } = pictures;
    canvas.width = a.naturalWidth;
    canvas.height = a.naturalHeight;
    const context = canvas.getContext("2d");
    if (!context) return;
    context.fillStyle = "#080a11";
    context.fillRect(0, 0, canvas.width, canvas.height);
    context.drawImage(a, 0, 0);
    if (!alignment) return;
    const drawB = (alpha: number) => {
      context.save();
      context.globalAlpha = alpha;
      context.setTransform(...alignment.transform);
      context.drawImage(b, 0, 0);
      context.restore();
    };
    if (mode === "schieben") {
      context.save();
      context.beginPath();
      context.rect(canvas.width * split, 0, canvas.width, canvas.height);
      context.clip();
      context.fillStyle = "#080a11";
      context.fillRect(canvas.width * split, 0, canvas.width, canvas.height);
      drawB(1);
      context.restore();
      context.strokeStyle = "rgb(210 174 109 / 90%)";
      // Zwei Bildschirmpunkte: Beim Verkleinern fiele eine in Bildpunkten gerechnete Linie ganz heraus.
      context.lineWidth = (2 * canvas.width) / Math.max(1, canvas.clientWidth);
      context.beginPath();
      context.moveTo(canvas.width * split, 0);
      context.lineTo(canvas.width * split, canvas.height);
      context.stroke();
    } else if (mode === "blenden") {
      drawB(blend);
    } else if (showB) {
      context.fillStyle = "#080a11";
      context.fillRect(0, 0, canvas.width, canvas.height);
      drawB(1);
    }
  });

  function drag(event: PointerEvent) {
    if (mode !== "schieben" || event.buttons !== 1) return;
    const rect = canvas.getBoundingClientRect();
    split = Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width));
  }
</script>

<svelte:window onkeydowncapture={(event) => !panel && dialogKey(event, onclose)} />

<div class="hintergrund" role="presentation" onclick={(event) => event.target === event.currentTarget && onclose()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="vergleich-titel">
    <div class="bild">
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <canvas bind:this={canvas} hidden={!pictures} onpointerdown={drag} onpointermove={drag}></canvas>
      {#if loadError}
        <p class="fehler">Bilder ließen sich nicht laden.</p>
      {:else if !pictures && choices.length}
        <p class="laedt">Bilder werden geladen …</p>
      {/if}
    </div>
    <div class="seite">
      <h2 id="vergleich-titel">Versionen vergleichen</h2>
      <p class="erklaerung">
        Links „{fileName(image)}“, rechts die gewählte Fassung, über die Himmelskoordinaten deckungsgleich gelegt, auch
        bei anderem Zuschnitt oder gedreht.
      </p>
      {#if choices.length}
        <select class="feld" bind:value={chosen} aria-label="Vergleichen mit">
          {#each choices as choice (choice.key)}<option value={choice.key}>{choice.label}</option>{/each}
        </select>
      {:else}
        <p class="erklaerung">
          Es gibt keine zweite Fassung mit Himmelskoordinaten in {title(project).name} oder anderen Ordnern desselben
          Objekts.
        </p>
      {/if}
      <div class="optionen">
        <label><input type="radio" bind:group={mode} value="schieben" /> Schieben</label>
        <label><input type="radio" bind:group={mode} value="blenden" /> Überblenden</label>
        <label><input type="radio" bind:group={mode} value="blinken" /> Blinken</label>
      </div>
      {#if mode === "blenden"}
        <input type="range" min="0" max="1" step="0.01" bind:value={blend} aria-label="Anteil der zweiten Fassung" />
      {:else if mode === "schieben"}
        <p class="erklaerung">Im Bild ziehen, um die Trennlinie zu verschieben.</p>
      {/if}
      {#if pictures}
        {#if pictures.alignment}
          <p class="zahl leise">
            Überlappung etwa {Math.round(pictures.alignment.overlap * 100)} %, Abweichung der Ausrichtung höchstens
            {pictures.alignment.residual.toFixed(1).replace(".", ",")} px
          </p>
        {:else}
          <p class="erklaerung">Die beiden Bilder zeigen keinen gemeinsamen Himmelsausschnitt.</p>
        {/if}
      {/if}
      <div class="knoepfe">
        <button class="knopf" onclick={onclose}>Schließen</button>
        <button class="knopf haupt" onclick={() => (panel = true)} disabled={!pictures?.alignment}>Als Tafel …</button>
      </div>
    </div>
  </div>
</div>

{#if panel && choice}
  <ComparePanelDialog
    first={{ image, project }}
    second={{ image: choice.image, project: choice.project }}
    members={[project.id, ...siblings.map((sibling) => sibling.id)]}
    {folder}
    onclose={() => (panel = false)}
  />
{/if}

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
    grid-template-columns: minmax(0, 1fr) 300px;
    grid-template-rows: minmax(0, 1fr);
    gap: 24px;
    width: min(1280px, calc(100vw - 48px));
    height: min(860px, calc(100vh - 60px));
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
  }

  canvas {
    width: auto;
    height: auto;
    max-width: 100%;
    /* Dialoghöhe minus Innenabstand: so bleibt das Seitenverhältnis erhalten. */
    max-height: calc(min(860px, 100vh - 60px) - 48px);
    cursor: ew-resize;
    touch-action: none;
  }

  canvas[hidden] {
    display: none;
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
    gap: 10px;
  }

  h2 {
    font: 400 24px/1.25 var(--serif);
  }

  .erklaerung,
  .leise {
    color: var(--grau);
    font-size: 13px;
  }

  .optionen {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    font-size: 13px;
  }

  .knoepfe {
    display: flex;
    justify-content: flex-end;
    gap: 12px;
    margin-top: auto;
  }

  .haupt {
    border-color: var(--gold-matt);
    color: var(--gold);
  }
</style>
